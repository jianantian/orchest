//! Host-side reader. Only the authorized, reduced facts cross the pipe.
//! The caller owns the DB path, permission check and opaque segment identifier.
use orchest::{
    model::ContentBlock,
    session::{
        input::Fact,
        results::{read_results, ResultQuery},
        Address, SessionEvent, SessionEventKind as K, SessionStore, SqliteSessionStore,
    },
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{self, Write},
    path::PathBuf,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    segment: String,
    address: Address,
    through: u64,
    #[serde(default)]
    text: Vec<u64>,
    #[serde(default)]
    tools: Vec<String>,
    #[serde(default)]
    outputs: Vec<u64>,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), &'static str> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("expected local database path")?;
    let selection = serde_json::from_reader(io::stdin().lock()).map_err(|_| "invalid selection")?;
    if let Some(mode) = std::env::args_os().nth(2) {
        if mode != "--atif" {
            return Err("expected --atif");
        }
        let db = SqliteSessionStore::open_reader(path.into())
            .await
            .map_err(|_| "reader unavailable")?;
        let doc = document(&db, &selection).await?;
        return io::stdout()
            .lock()
            .write_all(doc.as_jsonl().as_bytes())
            .map_err(|_| "write failed");
    }
    let source = read(path.into(), &selection).await?;
    writeln!(io::stdout().lock(), "{source}").map_err(|_| "write failed")
}

async fn document(
    db: &dyn SessionStore,
    selection: &Selection,
) -> Result<orchest::trajectory::Trajectory, &'static str> {
    use orchest::trajectory::{Disclosure, Trajectory};
    let mut allow = Disclosure::default();
    allow.text.extend(&selection.text);
    allow.tools.extend(selection.tools.iter().cloned());
    allow.outputs.extend(&selection.outputs);
    Trajectory::committed(
        &selection.segment,
        db,
        &selection.address,
        selection.through,
        &allow,
    )
    .await
    .map_err(|_| "trajectory unavailable")
}

// Independent two-read reference path for the Python coverage check.
async fn read(path: PathBuf, selection: &Selection) -> Result<Value, &'static str> {
    let db = SqliteSessionStore::open_reader(path)
        .await
        .map_err(|_| "reader unavailable")?;
    let address = &selection.address;
    let mut query = ResultQuery::new(address.clone());
    query.through = Some(selection.through);
    // The result page bounds the export. Its output bodies are never forwarded.
    let page = read_results(&db, &query)
        .await
        .map_err(|_| "result range unavailable")?;
    let origins: Vec<_> = page
        .results
        .into_iter()
        .map(|r| (r.seq, r.start_seq, r.work_seq))
        .collect();
    let snapshot = db
        .input_snapshot(&address.session_id)
        .await
        .map_err(|_| "snapshot unavailable")?;
    if snapshot.identity != Some((address.scope.clone(), address.instance))
        || snapshot.meta.session_id != address.session_id
        || snapshot.durable_seq.is_none_or(|end| end < page.through)
    {
        return Err("source changed");
    }
    // Same append-only instance. Ignore subsequent commits, even on reconnect.
    let events = snapshot
        .events
        .get(..page.through as usize)
        .ok_or("source shortened")?;
    let mut facts = reduce(events, selection)?;
    let mut notes = facts.iter_mut().filter(|f| f.get("terminal").is_some());
    let mut terminals = Vec::new();
    for (seq, start, work) in origins {
        let note = notes
            .next()
            .filter(|n| n["seq"] == seq)
            .ok_or("terminal mismatch")?;
        note["start"] = json!(start);
        note["work"] = json!(work);
        terminals.push(seq);
    }
    if notes.next().is_some() {
        return Err("extra terminal");
    }
    Ok(
        json!({"segment":selection.segment,"through":page.through,"terminals":terminals,"facts":facts}),
    )
}

struct Call<'a> {
    key: String,
    name: &'a str,
    dispatched: bool,
    closed: bool,
}

#[derive(Default)]
struct Group<'a> {
    // Duplicate IDs in one group are ambiguous, even if one was already closed.
    calls: HashMap<&'a str, Option<Call<'a>>>,
}

impl<'a> Group<'a> {
    fn blocks(
        &mut self,
        seq: u64,
        blocks: &'a [ContentBlock],
        allow: &Selection,
        agent: bool,
    ) -> Vec<Value> {
        blocks
            .iter()
            .enumerate()
            .map(|(index, block)| match block {
                ContentBlock::Text(text) if allow.text.contains(&seq) => json!({"text":text}),
                ContentBlock::ToolUse { id, name, .. } if agent => {
                    let key = format!("e{seq}b{index}");
                    let visible = !name.is_empty() && allow.tools.contains(name);
                    self.calls
                        .entry(id)
                        .and_modify(|slot| *slot = None)
                        .or_insert_with(|| {
                            visible.then(|| Call {
                                key: key.clone(),
                                name,
                                dispatched: false,
                                closed: false,
                            })
                        });
                    if visible {
                        json!({"call":key,"name":name})
                    } else {
                        json!({"omitted":"tool"})
                    }
                }
                // Includes private reasoning, attachments and unsupported content.
                _ => json!({"omitted":"content"}),
            })
            .collect()
    }

    fn dispatch(&mut self, id: &'a str, name: &str) -> Value {
        let Some(Some(call)) = self.calls.get_mut(id) else {
            return json!({"gap":"unlinked_dispatch"});
        };
        if call.name != name || call.dispatched || call.closed {
            self.calls.insert(id, None);
            return json!({"gap":"conflicting_dispatch"});
        }
        call.dispatched = true;
        json!({"dispatch":call.key})
    }

    fn result(&mut self, id: &str, content: &Value, visible: bool) -> Value {
        let Some(Some(call)) = self.calls.get_mut(id) else {
            return json!({"gap":"unlinked_result"});
        };
        if call.closed {
            return json!({"gap":"duplicate_result"});
        }
        call.closed = true;
        let state = match content.pointer("/error/code").and_then(Value::as_str) {
            Some("TOOL_OUTCOME_UNKNOWN") => "unknown",
            Some("TOOL_NOT_STARTED" | "TOOL_ABORTED_BEFORE_DISPATCH") => {
                if call.dispatched {
                    return json!({"gap":"conflicting_result"});
                }
                "not_started"
            }
            _ if !call.dispatched => return json!({"gap":"result_without_dispatch"}),
            _ => "returned",
        };
        let mut fact = json!({"result":call.key,"state":state});
        if visible && state == "returned" {
            fact["output"] = json!(content
                .as_str()
                .map_or_else(|| content.to_string(), str::to_owned));
        }
        fact
    }
}

fn reduce(events: &[SessionEvent], allow: &Selection) -> Result<Vec<Value>, &'static str> {
    let mut group = Group::default();
    let mut accepted = HashMap::new();
    let mut facts = vec![];
    for e in events {
        if matches!(
            e.kind,
            K::RunEnded { .. } | K::RunFailed { .. } | K::RunAborted { .. }
        ) {
            group.calls.clear();
        }
        let seq = e.seq;
        let mut fact = match &e.kind {
            K::StepStarted { .. } | K::StepEnded { .. } | K::StepInterrupted { .. } => {
                group.calls.clear();
                continue;
            }
            K::RunStarted { .. } | K::Handoff { .. } => {
                group.calls.clear();
                let boundary = if matches!(e.kind, K::Handoff { .. }) {
                    "handoff"
                } else {
                    "launch"
                };
                json!({"boundary": boundary})
            }
            K::Compacted { .. } => json!({"boundary":"compaction"}),
            K::InputV1 {
                fact: Fact::Accepted { input, .. },
            } => {
                accepted.insert(&input.id, (seq, &input.content));
                continue;
            }
            K::InputV1 {
                fact: Fact::Included { id, .. },
            } => {
                let (origin, content) = accepted.remove(id).ok_or("unbound input")?;
                json!({"role":"user","accepted":origin,"parts":group.blocks(seq,content,allow,false)})
            }
            K::UserMessage { content } => {
                json!({"role":"user","parts":group.blocks(seq,content,allow,false)})
            }
            K::SystemMessage { content } => {
                json!({"role":"system","parts":group.blocks(seq,content,allow,false)})
            }
            K::AssistantMessage { content } => {
                json!({"role":"agent","parts":group.blocks(seq,content,allow,true)})
            }
            K::ToolDispatched {
                tool_use_id,
                tool_name,
                ..
            } => group.dispatch(tool_use_id, tool_name),
            K::ToolResult {
                tool_use_id,
                content,
            } => group.result(tool_use_id, content, allow.outputs.contains(&seq)),
            K::RunEnded { stop_reason, .. } => {
                // StopReason::Other may contain provider text.
                let stop = if matches!(stop_reason, orchest::model::StopReason::Other(_)) {
                    json!("Other")
                } else {
                    json!(stop_reason)
                };
                json!({"terminal":"completed", "stop":stop})
            }
            K::RunFailed { kind, .. } => json!({"terminal":"failed","failure":kind}),
            K::RunAborted { cancel_reason, .. } => {
                json!({"terminal":"aborted","cancel":cancel_reason})
            }
            _ => continue,
        };
        fact["seq"] = json!(seq);
        facts.push(fact);
    }
    Ok(facts)
}

#[cfg(test)]
mod tests;
