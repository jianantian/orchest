use super::facts::{Facts, Gap, Resource, Slot};
use crate::model::{ContentBlock, Message, ToolDef};
use crate::run::{
    context_budget::{tokens, ContextBudget},
    ModelConfig,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Evidence {
    pub slot: Slot,
    pub depends_on: Vec<Resource>,
    pub valid_until: u64,
}

// These are explicit obligations and current grants for one recipient.
// No intent extraction, IO, or inference of freshness from the last log entry.
#[derive(Default)]
pub(super) struct Selection {
    pub authorized: bool,
    pub denied: BTreeSet<Slot>,
    pub required: BTreeSet<Resource>,
    pub current: BTreeSet<Resource>,
    pub supplied: BTreeSet<Resource>,
    pub require_current: BTreeSet<Resource>,
    // Only a trusted source can establish replacement or partial invalidation.
    pub superseded: BTreeMap<Resource, Resource>,
    pub invalid_ranges: BTreeMap<Resource, BTreeSet<String>>,
    pub optional_timeouts: BTreeSet<Resource>,
    pub evidence: Vec<Evidence>,
    pub now: u64,
}

#[derive(Debug, PartialEq)]
pub(super) struct RequestPlan {
    pub messages: Vec<Message>,
    pub receipts: BTreeMap<Slot, Slot>,
    pub stale: BTreeSet<Slot>,
    pub retired: BTreeSet<Slot>,
    pub annotated: BTreeSet<Slot>,
    pub optional_timeouts: usize,
}

impl Facts {
    fn select(&self, selection: &Selection) -> Result<BTreeSet<Slot>, Gap> {
        // All original blocks must remain visible in this first experiment.
        // If any is forbidden, even a receipt could disclose its existence.
        if !selection.authorized || !selection.denied.is_empty() {
            return Err(Gap::Forbidden);
        }
        // A dynamic snapshot cannot silently confirm two revisions of one range.
        // Versions pinned for comparison are historical, not competing heads.
        let mut heads = BTreeSet::new();
        for r in &selection.current {
            if !r.complete() || !heads.insert((&r.scope, &r.generation, &r.object, &r.range)) {
                return Err(Gap::Conflict);
            }
        }
        let present: BTreeSet<_> = self.observations.values().collect();
        for r in selection.required.iter().chain(&selection.require_current) {
            if !present.contains(r) && !selection.supplied.contains(r) {
                return Err(Gap::Unavailable);
            }
        }
        if !selection.require_current.is_subset(&selection.current) {
            return Err(Gap::Unavailable);
        }
        let mut stale = BTreeSet::new();
        for e in &selection.evidence {
            if !self.results.contains_key(&e.slot) {
                return Err(Gap::Unavailable);
            }
            if !e.depends_on.iter().all(Resource::complete) {
                return Err(Gap::Conflict);
            }
            if selection.now >= e.valid_until
                || e.depends_on.iter().any(|r| {
                    !selection.current.contains(r)
                        || selection.invalid_ranges.contains_key(r)
                        || selection.superseded.contains_key(r)
                })
            {
                stale.insert(e.slot);
            }
        }
        // A stale result may still be quoted as history. It cannot by itself
        // satisfy an obligation to supply a current observation.
        let valid: BTreeSet<_> = self
            .observations
            .iter()
            .filter_map(|(slot, r)| (!stale.contains(slot)).then_some(r))
            .collect();
        if selection.require_current.iter().any(|r| {
            selection.invalid_ranges.contains_key(r)
                || selection.superseded.contains_key(r)
                || (!valid.contains(r) && !selection.supplied.contains(r))
        }) {
            return Err(Gap::Unavailable);
        }
        Ok(stale)
    }

    // Walk original slots, never index iteration order. Retain a body per
    // resource version/range and require byte-equivalent registered results.
    fn representations(
        &self,
        stale: &BTreeSet<Slot>,
    ) -> Result<BTreeMap<Slot, (Slot, Value)>, Gap> {
        let mut first = BTreeMap::new();
        let mut replacements = BTreeMap::new();
        for (&slot, resource) in &self.observations {
            if stale.contains(&slot) {
                continue;
            }
            let ContentBlock::ToolResult {
                content,
                tool_use_id,
            } = &self.messages[slot.0].content[slot.1]
            else {
                return Err(Gap::Protocol);
            };
            let (anchor, body, id) = *first
                .entry(resource)
                .or_insert((slot, content, tool_use_id));
            if body != content {
                return Err(Gap::Conflict);
            }
            if slot != anchor {
                let short = json!({"status":"read","revision":resource.revision,"body_omitted":true,"same_as_tool_use_id":id});
                if tokens(&short) < tokens(content) {
                    replacements.insert(slot, (anchor, short));
                }
            }
        }
        Ok(replacements)
    }

    pub fn plan(
        &self,
        selection: &Selection,
        model: &ModelConfig,
        tools: &[ToolDef],
    ) -> Result<RequestPlan, Gap> {
        let stale = self.select(selection)?;
        let replacements = self.representations(&stale)?;
        let mut messages = self.messages.clone();
        let mut receipts = BTreeMap::new();
        for (slot, (anchor, receipt)) in replacements {
            let ContentBlock::ToolResult { content, .. } = &mut messages[slot.0].content[slot.1]
            else {
                return Err(Gap::Protocol);
            };
            *content = receipt;
            receipts.insert(slot, anchor);
        }
        let mut retired = BTreeSet::new();
        let mut annotated = BTreeSet::new();
        for (&slot, old) in &self.observations {
            let ContentBlock::ToolResult { content, .. } = &mut messages[slot.0].content[slot.1]
            else {
                return Err(Gap::Protocol);
            };
            if let Some(next) = selection.superseded.get(old) {
                if old.scope != next.scope
                    || old.object != next.object
                    || old.generation != next.generation
                    || old.range != next.range
                    || next == old
                    || !selection.require_current.contains(next)
                    || selection.superseded.contains_key(next)
                {
                    return Err(Gap::Conflict);
                }
                if !selection.required.contains(old)
                    && !selection.require_current.contains(old)
                    && !selection.evidence.iter().any(|e| {
                        e.slot == slot
                            || e.depends_on.contains(old)
                            || self.observations.get(&e.slot) == Some(old)
                    })
                    && !selection.invalid_ranges.contains_key(old)
                {
                    *content = json!({"status":"read","revision":old.revision,"body_omitted":true,"historical":true});
                    receipts.remove(&slot);
                    retired.insert(slot);
                    continue;
                }
            }
            if !receipts.contains_key(&slot) {
                if let Some(ranges) = selection.invalid_ranges.get(old) {
                    *content = json!({"historical_result":content,"no_longer_current":ranges});
                    annotated.insert(slot);
                }
            }
        }
        let plan = RequestPlan {
            retired,
            annotated,
            optional_timeouts: selection.optional_timeouts.len(),
            messages,
            receipts,
            stale,
        };
        plan.validate(self, &plan.messages)?;
        if ContextBudget::estimate(model, &plan.messages, tools).is_some_and(|b| !b.fits()) {
            return Err(Gap::Capacity);
        }
        Ok(plan)
    }
}

impl RequestPlan {
    // Fixed layout: no insertions in a tool group, role changes, missing
    // anchors, or changes to protected text are allowed.
    pub fn validate(&self, facts: &Facts, candidate: &[Message]) -> Result<(), Gap> {
        if candidate.len() != facts.messages.len() {
            return Err(Gap::Protocol);
        }
        for (i, (old, new)) in facts.messages.iter().zip(candidate).enumerate() {
            if old.role != new.role || old.content.len() != new.content.len() {
                return Err(Gap::Protocol);
            }
            for (j, (a, b)) in old.content.iter().zip(&new.content).enumerate() {
                let slot = Slot(i, j);
                if let Some(&anchor) = self.receipts.get(&slot) {
                    if anchor >= slot
                        || self.receipts.contains_key(&anchor)
                        || facts.observations.get(&anchor) != facts.observations.get(&slot)
                        || b != &self.messages[i].content[j]
                        || !matches!((a,b),(ContentBlock::ToolResult{tool_use_id:x,..},ContentBlock::ToolResult{tool_use_id:y,..}) if x==y)
                    {
                        return Err(Gap::Protocol);
                    }
                } else if self.retired.contains(&slot) || self.annotated.contains(&slot) {
                    if !facts.observations.contains_key(&slot)
                        || b != &self.messages[i].content[j]
                        || !matches!((a,b),(ContentBlock::ToolResult{tool_use_id:x,..},ContentBlock::ToolResult{tool_use_id:y,..}) if x==y)
                    {
                        return Err(Gap::Protocol);
                    }
                } else if a != b {
                    return Err(Gap::Protocol);
                }
            }
        }
        Ok(())
    }
}
