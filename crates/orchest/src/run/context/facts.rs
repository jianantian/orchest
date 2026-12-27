use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

use crate::model::{ContentBlock, Message, Role};
use crate::session::inspection::ExecutionFingerprint;
use crate::session::{summarize_args, SessionEventKind as Event, SessionLog, SessionProjection};
use crate::tool::{registry::ToolRegistry, Approval, ToolExecutionMode};

// Positions are local to a single, immutable log snapshot. No lookup across sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Slot(pub usize, pub usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Origin {
    pub assistant: u64,
    pub call_block: usize,
    pub dispatch: u64,
    pub result: u64,
}

/// An immutable observation. Scope includes the workspace or account.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resource {
    pub scope: String,
    pub object: String,
    pub generation: String,
    pub revision: String,
    pub range: String,
}

// Supplied by the trusted registration, independent of model arguments
// and result JSON. The digest covers the complete expected text.
// Only the registered immutable result format is eligible.
pub(super) struct RegisteredRead {
    pub tool: String,
    pub input: Value,
    pub resource: Resource,
    pub digest: String,
    pub source: ExecutionFingerprint,
}

pub(super) fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

// Bind the separately supplied content hash to its registered object identity.
pub(super) fn bound_digest(key: &Value, hash: &str) -> String {
    digest(&serde_json::json!([key, hash]).to_string())
}
impl Resource {
    pub(super) fn complete(&self) -> bool {
        [
            &self.scope,
            &self.generation,
            &self.object,
            &self.revision,
            &self.range,
        ]
        .iter()
        .all(|field| !field.trim().is_empty())
    }

    pub(super) fn key(&self) -> Value {
        serde_json::json!([
            self.scope,
            self.generation,
            self.object,
            self.revision,
            self.range
        ])
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Gap {
    Protocol,
    Forbidden,
    Unavailable,
    Conflict,
    Capacity,
}

pub(super) struct Facts {
    pub messages: Vec<Message>,
    pub inputs: BTreeSet<Slot>,
    pub results: BTreeMap<Slot, Origin>,
    pub observations: BTreeMap<Slot, Resource>,
}

struct Call<'a> {
    name: &'a str,
    input: &'a Value,
    event: u64,
    block: usize,
    dispatch: Option<(u64, bool)>,
}

impl Facts {
    // Fold from the beginning so a partial replay cannot publish stale indexes.
    pub fn collect(
        log: &SessionLog,
        tools: &ToolRegistry,
        reads: &[RegisteredRead],
    ) -> Result<Self, Gap> {
        let mut projection = SessionProjection::default();
        let mut calls = BTreeMap::new();
        let mut origins = BTreeMap::new();
        let mut approved = false;
        let mut source = None;
        for event in log.events() {
            projection.apply(event);
            match &event.kind {
                Event::RunStarted { .. } => source = None,
                Event::ExecutionDescribed { fingerprint } => {
                    // A parked call belongs to the previous execution. It may
                    // complete, but cannot acquire the new binding retroactively.
                    approved |= !calls.is_empty();
                    source = Some(fingerprint);
                }
                Event::UserMessage { content } => {
                    // Inherited groups carry no dispatch provenance.
                    for item in content {
                        if let ContentBlock::ToolResult { tool_use_id, .. } = item {
                            calls.remove(tool_use_id).ok_or(Gap::Protocol)?;
                        }
                    }
                }
                Event::Handoff { .. } | Event::Compacted { .. } => {
                    if matches!(event.kind, Event::Handoff { .. }) {
                        source = None;
                    }
                    calls.clear();
                    origins.clear();
                }
                Event::AssistantMessage { content } => {
                    if !calls.is_empty() {
                        return Err(Gap::Protocol);
                    }
                    approved = false;
                    for (block, item) in content.iter().enumerate() {
                        if let ContentBlock::ToolUse { id, name, input } = item {
                            if id.is_empty() || calls.contains_key(id) {
                                return Err(Gap::Protocol);
                            }
                            calls.insert(
                                id,
                                Call {
                                    name,
                                    input,
                                    event: event.seq,
                                    block,
                                    dispatch: None,
                                },
                            );
                        }
                    }
                }
                Event::ApprovalV1 { .. } | Event::RequestOpened { .. } => approved = true,
                Event::ToolDispatched {
                    tool_use_id,
                    tool_name,
                    args_summary,
                } => {
                    let call = calls.get_mut(tool_use_id).ok_or(Gap::Protocol)?;
                    if call.name != tool_name || call.dispatch.is_some() {
                        return Err(Gap::Protocol);
                    }
                    // A shape match alone is never proof of actual argument values.
                    call.dispatch = Some((event.seq, &summarize_args(call.input) == args_summary));
                }
                Event::ToolResult {
                    tool_use_id,
                    content,
                } => {
                    let call = calls.remove(tool_use_id).ok_or(Gap::Protocol)?;
                    if let Some((dispatch, shape_matches)) = call.dispatch {
                        let origin = Origin {
                            assistant: call.event,
                            call_block: call.block,
                            dispatch,
                            result: event.seq,
                        };
                        let obs = if approved || !shape_matches {
                            None
                        } else {
                            verify(tools, reads, &call, content, source)?
                        };
                        origins.insert((projection.messages.len() - 1, tool_use_id), (origin, obs));
                    }
                }
                _ => {}
            }
        }
        if !calls.is_empty() || &projection != log.projection() {
            return Err(Gap::Protocol);
        }
        let messages = projection.model_messages();
        let offset = messages.len() - projection.messages.len();
        let mut inputs = BTreeSet::new();
        let mut results = BTreeMap::new();
        let mut observations = BTreeMap::new();
        // A visible anchor must have an unambiguous call ID in the entire
        // projected request, including any retained pre-compaction history.
        let mut visible = BTreeSet::new();
        let mut ambiguous = BTreeSet::new();
        let mut pending = BTreeSet::new();
        for (i, message) in messages.iter().enumerate() {
            if !pending.is_empty() && !matches!(message.role, Role::User | Role::Tool) {
                return Err(Gap::Protocol);
            }
            for (j, block) in message.content.iter().enumerate() {
                let slot = Slot(i, j);
                match block {
                    ContentBlock::ToolUse { id, .. } => {
                        if !visible.insert(id) {
                            ambiguous.insert(id);
                        }
                        if message.role != Role::Assistant || !pending.insert(id) {
                            return Err(Gap::Protocol);
                        }
                    }
                    ContentBlock::ToolResult { tool_use_id, .. } => {
                        if !matches!(message.role, Role::User | Role::Tool)
                            || !pending.remove(tool_use_id)
                        {
                            return Err(Gap::Protocol);
                        }
                        if let Some((origin, obs)) = origins
                            .remove(&(i.checked_sub(offset).ok_or(Gap::Protocol)?, tool_use_id))
                        {
                            results.insert(slot, origin);
                            if let Some(resource) = obs {
                                observations.insert(slot, resource);
                            }
                        }
                    }
                    _ if matches!(message.role, Role::User | Role::System) => {
                        if !pending.is_empty() {
                            return Err(Gap::Protocol);
                        }
                        inputs.insert(slot);
                    }
                    _ => {}
                }
            }
        }
        if !pending.is_empty() || !origins.is_empty() {
            return Err(Gap::Protocol);
        }
        if !ambiguous.is_empty() {
            observations.retain(|Slot(i,j),_| {
                matches!(&messages[*i].content[*j],ContentBlock::ToolResult{tool_use_id,..} if !ambiguous.contains(tool_use_id))
            });
        }
        Ok(Self {
            messages,
            inputs,
            results,
            observations,
        })
    }
}

fn verify(
    tools: &ToolRegistry,
    reads: &[RegisteredRead],
    call: &Call<'_>,
    content: &Value,
    source: Option<&ExecutionFingerprint>,
) -> Result<Option<Resource>, Gap> {
    let Some(tool) = tools.get(call.name) else {
        return Ok(None);
    };
    let meta = tool.metadata();
    if meta.effects.has_side_effects()
        || meta.approval != Approval::Never
        || !matches!(meta.execution_mode, ToolExecutionMode::Normal)
        || content.get("error").is_some()
    {
        return Ok(None);
    }
    let Some(source) = source else {
        return Ok(None);
    };
    let tool_key = format!("{:x}", Sha256::digest(call.name.as_bytes()));
    let Some(text) = content.get("text").and_then(Value::as_str) else {
        return Ok(None);
    };
    if !content.as_object().is_some_and(|o| o.len() == 2) {
        return Ok(None);
    }
    let Some(key) = content.get("key") else {
        return Ok(None);
    };
    let hash = bound_digest(key, &digest(text));
    let mut found = None;
    for read in reads
        .iter()
        .filter(|r| r.tool == call.name && &r.input == call.input && r.digest == hash)
    {
        let Some(expected) = read
            .source
            .tools
            .as_ref()
            .and_then(|map| map.get(&tool_key))
        else {
            continue;
        };
        if read.source.authorization_domain.is_none()
            || read.source.policy_revision.is_none()
            || source.authorization_domain != read.source.authorization_domain
            || source.context_policy() != read.source.policy_revision.as_deref()
            || expected.is_none()
            || source.tools.as_ref().and_then(|map| map.get(&tool_key)) != Some(expected)
        {
            continue;
        }
        if found.as_ref().is_some_and(|old| old != &read.resource) {
            return Err(Gap::Conflict);
        }
        found = Some(read.resource.clone());
    }
    // A bare payload fails the contract even if its bytes have a known hash.
    // The immutable read contract binds the full selector to the result as well.
    Ok(found.filter(|r| key == &r.key()))
}
