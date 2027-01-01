use crate::{
    budget::BudgetUsage,
    session::{SessionEvent, SessionEventKind as K},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// An independently identified attempt supplied by a consistent backend.
/// The ordinary Session v2 event stream cannot prove these amounts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AttemptUsage {
    pub instance: uuid::Uuid,
    pub start_seq: u64,
    pub step_seq: u64,
    pub attempt_id: uuid::Uuid,
    pub summary: bool,
    pub usage: BudgetUsage,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageReport {
    pub settled: Option<BudgetUsage>,
    pub settled_seq: Option<u64>,
    pub attempts: Vec<AttemptUsage>,
    /// Start positions of open or interrupted steps with incomplete accounting.
    pub unconfirmed_steps: Vec<u64>,
    pub needs_reconciliation: bool,
}

impl UsageReport {
    pub(super) fn fold(events: &[SessionEvent]) -> Self {
        let mut r = Self::default();
        let mut active = None;
        for e in events {
            match &e.kind {
                K::StepStarted { .. } => {
                    active = Some(e.seq);
                    r.unconfirmed_steps.push(e.seq);
                }
                K::StepInterrupted { .. } | K::RunStarted { .. } => active = None,
                K::StepEnded { budget_used, .. } | K::Handoff { budget_used, .. } => {
                    r.settled = Some(budget_used.clone());
                    r.settled_seq = Some(e.seq);
                    if matches!(e.kind, K::StepEnded { .. }) && active.take().is_some() {
                        r.unconfirmed_steps.pop();
                    }
                }
                _ => {}
            }
        }
        r.needs_reconciliation = !r.unconfirmed_steps.is_empty();
        r
    }

    // Partial attempt records never prove that all external charges were observed.
    pub(super) fn attach(
        &mut self,
        instance: uuid::Uuid,
        start: u64,
        step: u64,
        attempts: Vec<AttemptUsage>,
    ) {
        let mut seen = BTreeMap::new();
        let mut conflicts = BTreeSet::new();
        for a in attempts {
            if a.instance != instance || a.start_seq != start || a.step_seq != step {
                continue;
            }
            let id = a.attempt_id;
            if !a.usage.cost_usd.is_finite()
                || a.usage.cost_usd < 0.0
                || seen.get(&id).is_some_and(|v| v != &a)
            {
                conflicts.insert(id);
            } else {
                seen.insert(id, a);
            }
        }
        self.attempts = seen
            .into_values()
            .filter(|a| !conflicts.contains(&a.attempt_id))
            .collect();
    }
}
