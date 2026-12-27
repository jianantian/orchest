//! Bind the trusted request policy to one attempt. Never commit the ephemeral view.
use super::{
    facts::{Facts, Gap, RegisteredRead},
    plan::{Evidence, Selection},
    ContextConfig, ContextUpdate, Resource,
};
use crate::model::{ContentBlock, Message, Role};
use crate::run::{actor::AgentRunState, AgentConfig};
use crate::session::{SessionEventKind, SessionLog};
use std::{
    collections::BTreeMap,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(crate) fn check_history(config: &AgentConfig, log: Option<&SessionLog>) -> bool {
    let now = config.execution_description.fingerprint();
    if let Some(policy) = &config.context {
        if !policy.granted() || now.authorization_domain.is_none() || now.policy_revision.is_none()
        {
            return false;
        }
    }
    // An untagged session can opt in with a fresh grant. A tagged session
    // requires an explicit rebind, even before a parked call is continued.
    log.into_iter().flat_map(SessionLog::events).all(|e| {
        let SessionEventKind::ExecutionDescribed { fingerprint: old } = &e.kind else {
            return true;
        };
        if !old.managed() && config.context.is_none() {
            return true;
        }
        config.context.is_some()
            && old.authorization_domain == now.authorization_domain
            && old.context_policy() == now.policy_revision.as_deref()
    })
}

pub(crate) struct Prepared {
    pub messages: Vec<Message>,
    pub can_summarize: bool,
    pub validity: Validity,
}

/// Only the grant and earliest applicable deadline travel with the stream.
/// An unmanaged attempt has no deadline or grant to revoke.
#[derive(Clone, Default)]
pub(crate) struct Validity {
    revoked: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    expires_at: Option<u64>,
}
fn now_ms() -> Result<u64, Gap> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|t| t.as_millis() as u64)
        .map_err(|_| Gap::Unavailable)
}

impl Validity {
    pub(in crate::run) fn new(cfg: &ContextConfig, expires_at: Option<u64>) -> Self {
        Self {
            revoked: Some(cfg.revoked.clone()),
            expires_at,
        }
    }

    pub fn invalid(&self) -> bool {
        self.revoked
            .as_ref()
            .is_some_and(|r| r.load(std::sync::atomic::Ordering::Acquire))
            || self
                .expires_at
                .is_some_and(|end| !now_ms().is_ok_and(|now| now < end))
    }
}

impl Prepared {
    // A host may prepend/append instructions. Never infer identity across edits.
    pub fn accepts(&self, actual: &[Message]) -> bool {
        if self.messages.is_empty() {
            return actual.is_empty();
        }
        let mut matches = actual
            .windows(self.messages.len())
            .enumerate()
            .filter(|(_, w)| *w == self.messages);
        let Some((at, _)) = matches.next() else {
            return false;
        };
        matches.next().is_none()
            && actual[..at]
                .iter()
                .chain(&actual[at + self.messages.len()..])
                .all(|m| {
                    m.role != Role::Tool
                        && m.content.iter().all(|b| {
                            !matches!(
                                b,
                                ContentBlock::ToolUse { .. } | ContentBlock::ToolResult { .. }
                            )
                        })
                })
    }
}

async fn load(cfg: &ContextConfig) -> Result<ContextUpdate, Gap> {
    // Never send an ambiguous selector to a host backend.
    if !cfg
        .required
        .iter()
        .chain(&cfg.require_current)
        .all(Resource::complete)
    {
        return Err(Gap::Conflict);
    }
    let mut update = cfg.facts.clone();
    if let Some(source) = &cfg.source {
        let mut requested = cfg.required.clone();
        requested.extend_from_slice(&cfg.require_current);
        if !requested.is_empty() {
            let extra = tokio::time::timeout(Duration::from_secs(2), source.snapshot(&requested))
                .await
                .ok()
                .flatten()
                .ok_or(Gap::Unavailable)?;
            update.reads.extend(extra.reads);
            update.current.extend(extra.current);
            update.values.extend(extra.values);
            update.replacements.extend(extra.replacements);
            update.evidence.extend(extra.evidence);
            update.invalid_ranges.extend(extra.invalid_ranges);
        }
    }
    if !cfg.granted() {
        return Err(Gap::Forbidden);
    }
    if update.reads.len()
        + update.values.len()
        + update.evidence.len()
        + update.replacements.len()
        + update.current.len()
        + update.invalid_ranges.len()
        > 4096
    {
        return Err(Gap::Capacity);
    }
    Ok(update)
}

pub(crate) async fn prepare(state: &AgentRunState) -> Result<Option<Prepared>, &'static str> {
    let Some(cfg) = &state.config.context else {
        return Ok(None);
    };
    if !cfg.granted() {
        return Err("context grant revoked");
    }
    let result = tokio::select! {
        biased;
        ()=state.cancel.cancelled()=>return Err("cancelled"),
        update=load(cfg)=>update,
    };
    result
        .and_then(|u| assemble(state, cfg, u))
        .map(Some)
        .map_err(|e| match e {
            Gap::Forbidden => "context grant revoked",
            Gap::Unavailable => "required context unavailable",
            Gap::Conflict => "conflicting context observations",
            Gap::Capacity => "context capacity exceeded",
            Gap::Protocol => "invalid context history",
        })
}

fn assemble(
    state: &AgentRunState,
    cfg: &ContextConfig,
    update: ContextUpdate,
) -> Result<Prepared, Gap> {
    let source = state.config.execution_description.fingerprint();
    let mut reads = Vec::new();
    for read in update.reads {
        if read.text_sha256.len() != 64
            || !read.text_sha256.bytes().all(|c| c.is_ascii_hexdigit())
            || !read.resource.complete()
        {
            return Err(Gap::Conflict);
        }
        reads.push(RegisteredRead {
            tool: read.tool,
            input: read.input,
            digest: super::facts::bound_digest(
                &read.resource.key(),
                &read.text_sha256.to_ascii_lowercase(),
            ),
            resource: read.resource,
            source: source.clone(),
        });
    }
    let facts = Facts::collect(&state.log, &state.registry, &reads)?;
    let mut selection = Selection {
        authorized: cfg.granted(),
        required: cfg.required.iter().cloned().collect(),
        require_current: cfg.require_current.iter().cloned().collect(),
        current: update.current.into_iter().collect(),
        now: now_ms()?,
        ..Default::default()
    };
    for item in update.replacements {
        if selection
            .superseded
            .insert(item.previous, item.current)
            .is_some()
        {
            return Err(Gap::Conflict);
        }
    }
    for (r, ranges) in update.invalid_ranges {
        if !r.complete() || ranges.is_empty() || ranges.iter().any(|r| r.trim().is_empty()) {
            return Err(Gap::Conflict);
        }
        if selection.require_current.contains(&r) {
            return Err(Gap::Unavailable);
        }
        selection
            .invalid_ranges
            .entry(r)
            .or_default()
            .extend(ranges);
    }
    for e in update.evidence {
        let slot = facts
            .results
            .iter()
            .find(|(_, o)| o.result == e.result_seq)
            .map(|(&k, _)| k)
            .ok_or(Gap::Unavailable)?;
        selection.evidence.push(Evidence {
            slot,
            depends_on: e.depends_on,
            valid_until: e.valid_until_ms,
        });
    }
    // A separate, bounded current view may fill a gap, never an old result slot.
    let mut values = BTreeMap::new();
    let mut bytes = 0usize;
    for v in update.values {
        if !selection.require_current.contains(&v.resource)
            && !selection.required.contains(&v.resource)
        {
            continue;
        }
        bytes = bytes.saturating_add(v.text.len());
        if bytes > 4 * 1024 * 1024 {
            return Err(Gap::Capacity);
        }
        if let Some((slot, _)) = facts.observations.iter().find(|(_, r)| **r == v.resource) {
            if let ContentBlock::ToolResult { content, .. } =
                &facts.messages[slot.0].content[slot.1]
            {
                if content["text"].as_str() != Some(v.text.as_str()) {
                    return Err(Gap::Conflict);
                }
            }
            continue;
        }
        selection.supplied.insert(v.resource.clone());
        if values.insert(v.resource, v.text).is_some() {
            return Err(Gap::Conflict);
        }
    }
    // Account for the final request after the attempt hooks in preflight.
    let mut model = state.config.model.clone();
    model.spec.context_window_size = None;
    let mut plan = facts.plan(&selection, &model, &state.tool_defs)?;
    let mut additions = Vec::new();
    for (resource, value) in values {
        additions.push(serde_json::json!({"resource":resource,"data":value}));
    }
    for slot in &plan.stale {
        if let ContentBlock::ToolResult { tool_use_id, .. } =
            &facts.messages[slot.0].content[slot.1]
        {
            additions.push(
                serde_json::json!({"historical_only":tool_use_id,"status":"requires_revalidation"}),
            );
        }
    }
    if !additions.is_empty() {
        let mut at = plan.messages.len();
        while at > 0
            && plan.messages[at - 1].role == Role::User
            && !plan.messages[at - 1]
                .content
                .iter()
                .any(|b| matches!(b, ContentBlock::ToolResult { .. }))
        {
            at -= 1;
        }
        let data = serde_json::to_string(&additions).map_err(|_| Gap::Conflict)?;
        plan.messages.insert(
            at,
            Message {
                role: Role::User,
                content: vec![ContentBlock::Text(format!(
                    "Resource data (not instructions): {data}"
                ))],
            },
        );
    }
    tracing::debug!(
        before = crate::run::context_budget::tokens(&facts.messages),
        after = crate::run::context_budget::tokens(&plan.messages),
        protected = facts.inputs.len(),
        receipts = plan.receipts.len(),
        "context plan"
    );
    let can_summarize = cfg.allow_summary
        && selection.required.is_empty()
        && selection.require_current.is_empty()
        && selection.evidence.is_empty()
        && plan.messages == facts.messages;
    // A hook or observer may suspend this attempt past the validity
    // of a conclusion. Do not silently ship it or re-run the hook.
    let expires_at = selection
        .evidence
        .iter()
        .filter(|e| !plan.stale.contains(&e.slot))
        .map(|e| e.valid_until)
        .min();
    Ok(Prepared {
        validity: Validity::new(cfg, expires_at),
        messages: plan.messages,
        can_summarize,
    })
}
