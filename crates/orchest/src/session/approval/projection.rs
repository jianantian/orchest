use super::{Action, Decision, Fact, Wait};
use crate::session::{SessionEvent as Event, SessionEventKind as K, SessionProjection};

#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub wait: Wait,
    pub decision: Option<Decision>,
    pub cancellation: Option<Decision>,
    pub dispatch: Option<u64>,
    pub result: Option<u64>,
    pub unknown: bool,
}
impl Record {
    pub fn approved(&self) -> bool {
        self.cancellation.is_none()
            && self
                .decision
                .as_ref()
                .is_some_and(|d| d.action == Action::Approve)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Approvals {
    pub records: Vec<Record>,
    pub launch: u64,
    pub(crate) in_group: bool,
    pub(crate) invalid: bool,
}
impl Approvals {
    /// The record remains associated until its whole tool group closes.
    pub fn current(&self) -> Option<&Record> {
        self.records.last().filter(|_| self.in_group)
    }
}
impl SessionProjection {
    pub(crate) fn apply_approval(&mut self, event: &Event) -> Result<(), ()> {
        let a = &mut self.approvals;
        match &event.kind {
            K::RunStarted { .. } => a.launch = event.seq,
            K::ApprovalV1 {
                fact: Fact::AwaitFirst(w),
            } => {
                if a.in_group
                    || w.key.revision != event.seq
                    || w.launch != a.launch
                    || w.attempt != 1
                    || self.open_step != Some(w.step)
                    || self.inputs.work() != Some(w.work)
                    || w.key.request.as_str().is_empty()
                    || w.reference.is_nil()
                    || !w.execution.permits_reuse(&w.execution, &w.tool)
                    || self.unanswered.iter().filter(|c| c.id == w.call).count() != 1
                    || !self
                        .unanswered
                        .iter()
                        .any(|c| c.id == w.call && c.name == w.tool)
                    || self.unsettled.iter().any(|c| c.tool_use_id == w.call)
                    || a.records.iter().any(|r| {
                        r.wait.key.request == w.key.request || r.wait.key.address != w.key.address
                    })
                {
                    return Err(());
                }
                self.requests_opened += 1;
                self.budget_used = w.budget.clone();
                a.in_group = true;
                a.records.push(Record {
                    wait: *w.clone(),
                    decision: None,
                    cancellation: None,
                    dispatch: None,
                    result: None,
                    unknown: false,
                });
            }
            K::ApprovalV1 {
                fact: Fact::Decision(d),
            } => {
                let r = a.records.last_mut().ok_or(())?;
                if !a.in_group
                    || d.key != r.wait.key
                    || r.result.is_some()
                    || r.dispatch.is_some()
                    || r.cancellation.is_some()
                    || d.audit.trim().is_empty()
                {
                    return Err(());
                }
                if d.action == Action::Cancel
                    && r.decision
                        .as_ref()
                        .is_none_or(|v| v.action == Action::Approve)
                {
                    r.cancellation = Some(d.clone())
                } else if r.decision.is_none() && d.at_ms < r.wait.expires_ms {
                    r.decision = Some(d.clone())
                } else {
                    return Err(());
                }
            }
            K::ToolDispatched {
                tool_use_id,
                tool_name,
                args_summary,
            } if a.in_group => {
                let r = a.records.last_mut().ok_or(())?;
                if !r.approved()
                    || r.dispatch.is_some()
                    || r.result.is_some()
                    || r.wait.call != *tool_use_id
                    || r.wait.tool != *tool_name
                    || *args_summary != r.wait.marker()
                {
                    return Err(());
                }
                r.dispatch = Some(event.seq);
                self.budget_used.tool_calls_used =
                    self.budget_used.tool_calls_used.saturating_add(1);
            }
            K::ToolResult {
                tool_use_id,
                content,
            } if a.in_group => {
                let r = a.records.last_mut().ok_or(())?;
                if !self.unanswered.iter().any(|c| c.id == *tool_use_id) {
                    return Err(());
                }
                if r.wait.call == *tool_use_id {
                    if r.result.replace(event.seq).is_some() {
                        return Err(());
                    }
                    r.unknown = content.pointer("/error/code").and_then(|x| x.as_str())
                        == Some("TOOL_OUTCOME_UNKNOWN");
                }
            }
            K::StepEnded { .. } | K::StepInterrupted { .. } if a.in_group => {
                if a.current().is_none_or(|r| r.result.is_none()) || !self.unanswered.is_empty() {
                    return Err(());
                }
                a.in_group = false;
            }
            _ => (),
        }
        Ok(())
    }
}
impl Wait {
    /// Bound to the existing side effect ledger. Never contains effective arguments.
    pub fn marker(&self) -> serde_json::Value {
        serde_json::json!({"approval_v1":self.key.request,"revision":self.key.revision,"attempt":self.attempt,"digest":self.digest})
    }
}
