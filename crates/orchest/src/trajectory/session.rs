use super::{document::validate_id, Trajectory, TrajectoryError};
use crate::{
    model::{ContentBlock, StopReason},
    session::{
        input::Fact,
        inspection::Observation,
        results::{prefix, project, Prefix, ResultReadError},
        Address, SessionEvent, SessionEventKind as K, SessionStore,
    },
};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};

const NS: &str = "org.orchest.session";

/// Allow only the selected content in this instance and prefix.
/// The default permits structure and terminal categories, never bodies.
#[derive(Default)]
#[non_exhaustive]
pub struct Disclosure {
    /// All ordinary text blocks at these message or input inclusion positions.
    pub text: BTreeSet<u64>,
    /// Exact tool names to disclose. Arguments are always withheld.
    pub tools: BTreeSet<String>,
    /// Full returned values at these result positions for disclosed, linked tools.
    pub outputs: BTreeSet<u64>,
}

impl Trajectory {
    /// A single verified durable prefix. The caller authorizes the source and range.
    pub async fn committed(
        id: &str,
        store: &dyn SessionStore,
        address: &Address,
        through: u64,
        allow: &Disclosure,
    ) -> Result<Self, TrajectoryError> {
        Self::read(id, store, address, Prefix::Durable(Some(through)), allow).await
    }

    /// Export a host-authorized observation, including an in-memory run.
    /// Does not promise that the source can be reopened or resumed.
    pub async fn observed(
        id: &str,
        store: &dyn SessionStore,
        observation: &Observation,
        allow: &Disclosure,
    ) -> Result<Self, TrajectoryError> {
        let address = Address {
            scope: observation.scope.clone(),
            instance: observation.instance,
            session_id: observation.session_id.clone(),
        };
        Self::read(
            id,
            store,
            &address,
            Prefix::Observed(observation.seq),
            allow,
        )
        .await
    }

    async fn read(
        id: &str,
        store: &dyn SessionStore,
        address: &Address,
        range: Prefix,
        allow: &Disclosure,
    ) -> Result<Self, TrajectoryError> {
        validate_id(id)?;
        let basis = match range {
            Prefix::Durable(_) => "committed",
            Prefix::Observed(_) => "observed",
        };
        let snapshot = store
            .input_snapshot(&address.session_id)
            .await
            .map_err(ResultReadError::from)?;
        let events = prefix(&snapshot, address, range)?;
        let mut path = Segment {
            id,
            allow,
            step_start: None,
            steps: Vec::new(),
            notes: Vec::new(),
            calls: HashMap::new(),
            accepted: HashMap::new(),
        };
        project(events, |event, start, work| {
            path.observe(event, start, work)
        })?;
        let info = json!({"basis":basis,"through":events.len(),"notes":path.notes});
        Self::encode(id, json!({(NS):info}), path.steps)
    }
}

// The provider's ID can be reused. Correlate only inside a step, and point
// directly at the action's occurrence within its originating assistant message.
struct Call<'a> {
    name: &'a str,
    step: usize,
    action: usize,
    dispatched: bool,
    closed: bool,
}

struct Segment<'a> {
    id: &'a str,
    allow: &'a Disclosure,
    step_start: Option<u64>,
    steps: Vec<Value>,
    notes: Vec<Value>,
    calls: HashMap<&'a str, Option<Call<'a>>>,
    accepted: HashMap<&'a str, (u64, &'a [ContentBlock])>,
}

impl<'a> Segment<'a> {
    fn observe(&mut self, event: &'a SessionEvent, start: u64, work: Option<u64>) {
        let seq = event.seq;
        let mut note = match &event.kind {
            K::StepStarted { .. } | K::StepEnded { .. } | K::StepInterrupted { .. } => {
                self.step_start = matches!(event.kind, K::StepStarted { .. }).then_some(seq);
                self.calls.clear();
                return;
            }
            K::RunStarted { .. } => json!({"boundary":"launch"}),
            K::Handoff { .. } => json!({"boundary":"handoff"}),
            K::Compacted { .. } => json!({"boundary":"compaction"}),
            K::InputV1 {
                fact: Fact::Accepted { input, .. },
            } => {
                self.accepted.insert(&input.id, (seq, &input.content));
                return;
            }
            K::InputV1 {
                fact: Fact::Included { id: input, .. },
            } => {
                if let Some((accepted, content)) = self.accepted.remove(input.as_str()) {
                    return self.message(seq, "user", Some(accepted), content);
                }
                json!({"gap":"unbound_input"})
            }
            K::SystemMessage { content } => return self.message(seq, "system", None, content),
            K::UserMessage { content } => return self.message(seq, "user", None, content),
            K::AssistantMessage { content } => return self.message(seq, "agent", None, content),
            K::ToolDispatched {
                tool_use_id,
                tool_name,
                ..
            } => {
                self.dispatch(seq, tool_use_id, tool_name);
                return;
            }
            K::ToolResult {
                tool_use_id,
                content,
            } => {
                self.result(seq, tool_use_id, content, self.allow.outputs.contains(&seq));
                return;
            }
            K::RunEnded { stop_reason, .. } => {
                let stop = match stop_reason {
                    StopReason::Other(_) => json!("Other"),
                    other => json!(other),
                };
                json!({"terminal":"completed","stop":stop,"start":start,"work":work})
            }
            K::RunFailed { kind, .. } => {
                json!({"terminal":"failed","failure":kind,"start":start,"work":work})
            }
            K::RunAborted { cancel_reason, .. } => {
                json!({"terminal":"aborted","cancel":cancel_reason,"start":start,"work":work})
            }
            _ => return,
        };
        self.calls.clear();
        self.step_start = None;
        note["seq"] = json!(seq);
        self.notes.push(note);
    }

    fn message(&mut self, seq: u64, role: &str, accepted: Option<u64>, blocks: &'a [ContentBlock]) {
        let mut content = Vec::new();
        let mut actions = Vec::new();
        let mut omitted = Vec::new();
        for (index, block) in blocks.iter().enumerate() {
            match block {
                ContentBlock::Text(text) if self.allow.text.contains(&seq) => {
                    content.push(json!({"type":"text","text":text}))
                }
                ContentBlock::ToolUse { id: raw, name, .. } if role == "agent" => {
                    let visible = self.step_start.is_some()
                        && !name.trim().is_empty()
                        && self.allow.tools.contains(name);
                    self.calls
                        .entry(raw)
                        .and_modify(|c| *c = None)
                        .or_insert_with(|| {
                            (visible && !raw.is_empty()).then_some(Call {
                                name,
                                step: self.steps.len(),
                                action: actions.len(),
                                dispatched: false,
                                closed: false,
                            })
                        });
                    if !visible {
                        omitted.push(json!([index, "tool"]));
                        continue;
                    }
                    let key = format!("e{seq}b{index}");
                    let alias = format!("{}-{key}", self.id);
                    content.push(json!({"type":"action","action_id":alias}));
                    actions.push(json!({"action_id":alias,"name":name,"extensions":{(NS):{"call":key,"state":"proposed","arguments":"withheld"}}}));
                }
                _ => omitted.push(json!([index, "content"])),
            }
        }
        let mut origin = json!({"seq":seq});
        // An assistant message imported by start_with_messages is not a fresh
        // generation. Only attest an enclosing step when the log supplies one.
        if role == "agent" {
            origin["step_start"] = json!(self.step_start);
        }
        if let Some(a) = accepted {
            origin["accepted"] = json!(a);
        }
        if !omitted.is_empty() {
            origin["omitted"] = Value::Array(omitted);
        }
        let mut step = json!({"source":role,"extensions":{(NS):origin}});
        if !content.is_empty() {
            step["content"] = Value::Array(content);
        }
        if !actions.is_empty() {
            step["actions"] = Value::Array(actions);
        }
        self.steps.push(step);
    }

    fn dispatch(&mut self, seq: u64, raw: &str, name: &str) {
        let Some(Some(call)) = self.calls.get_mut(raw) else {
            self.notes
                .push(json!({"seq":seq,"gap":"unlinked_dispatch"}));
            return;
        };
        if call.name != name || call.dispatched || call.closed {
            call.closed = true;
            self.notes
                .push(json!({"seq":seq,"gap":"conflicting_dispatch"}));
            return;
        }
        call.dispatched = true;
        let origin = &mut self.steps[call.step]["actions"][call.action]["extensions"][NS];
        origin["state"] = json!("dispatched");
        origin["dispatch"] = json!(seq);
    }

    fn result(&mut self, seq: u64, raw: &str, content: &Value, visible: bool) {
        let Some(Some(call)) = self.calls.get_mut(raw) else {
            self.notes.push(json!({"seq":seq,"gap":"unlinked_result"}));
            return;
        };
        if call.closed {
            self.notes.push(json!({"seq":seq,"gap":"duplicate_result"}));
            return;
        }
        call.closed = true;
        let state = match content.pointer("/error/code").and_then(Value::as_str) {
            Some("TOOL_OUTCOME_UNKNOWN") => "unknown",
            Some("TOOL_NOT_STARTED" | "TOOL_ABORTED_BEFORE_DISPATCH") if call.dispatched => {
                self.notes
                    .push(json!({"seq":seq,"gap":"conflicting_result"}));
                return;
            }
            Some("TOOL_NOT_STARTED" | "TOOL_ABORTED_BEFORE_DISPATCH") => "not_started",
            _ if !call.dispatched => {
                self.notes
                    .push(json!({"seq":seq,"gap":"result_without_dispatch"}));
                return;
            }
            _ => "returned",
        };
        let action = &mut self.steps[call.step]["actions"][call.action];
        let origin = &mut action["extensions"][NS];
        origin["state"] = json!(state);
        origin["result"] = json!(seq);
        if state == "returned" {
            if visible {
                let text = content
                    .as_str()
                    .map_or_else(|| content.to_string(), str::to_owned);
                action["output"] = json!([{"type":"text","text":text}]);
            } else {
                origin["output"] = json!("withheld");
            }
        }
    }
}
