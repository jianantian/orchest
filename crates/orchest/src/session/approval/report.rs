use super::{Action, Key, Record};
use crate::session::{
    input::{persistence, InputError},
    inspection::Observation,
    SessionStore,
};
use serde::{Deserialize, Serialize};
/// Host clock. Returning None prevents time-sensitive authorization.
pub type Clock = fn() -> Option<u64>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Unconfirmed,
    Waiting,
    Revalidate,
    Denied,
    Expired,
    Cancelled,
    Unknown,
    Settled,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub key: Key,
    pub work: u64,
    pub launch: u64,
    pub step: u32,
    pub call: String,
    pub expires_ms: u64,
    pub decision: Option<Action>,
    pub decided_ms: Option<u64>,
    pub cancelled_ms: Option<u64>,
    pub dispatch: Option<u64>,
    pub result: Option<u64>,
    pub stage: Stage,
}
impl Record {
    pub fn view(&self, confirmed: bool, now: Option<u64>) -> View {
        let w = &self.wait;
        let stage = if !confirmed {
            Stage::Unconfirmed
        } else if self.unknown || (self.dispatch.is_some() && self.result.is_none()) {
            Stage::Unknown
        } else if self.result.is_some() {
            Stage::Settled
        } else if self.cancellation.is_some() {
            Stage::Cancelled
        } else if self
            .decision
            .as_ref()
            .is_some_and(|d| d.action == Action::Deny)
        {
            Stage::Denied
        } else {
            match now {
                None => Stage::Unconfirmed,
                Some(t) if t >= w.expires_ms => Stage::Expired,
                _ if self.approved() => Stage::Revalidate,
                _ => Stage::Waiting,
            }
        };
        View {
            key: w.key.clone(),
            work: w.work,
            launch: w.launch,
            step: w.step,
            call: w.call.clone(),
            expires_ms: w.expires_ms,
            decision: self.decision.as_ref().map(|d| d.action),
            decided_ms: self.decision.as_ref().map(|d| d.at_ms),
            cancelled_ms: self.cancellation.as_ref().map(|d| d.at_ms),
            dispatch: self.dispatch,
            result: self.result,
            stage,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub observation: Observation,
    pub durable_seq: Option<u64>,
    pub approvals: Vec<View>,
}
/// Inspect without acquiring the session lease or opening the argument store.
pub async fn inspect(
    store: &dyn SessionStore,
    id: &str,
    clock: Clock,
) -> Result<Report, InputError> {
    let (receipt, log) = persistence::load(store, id, None).await?;
    let address = receipt.address;
    let now = clock();
    let mut approvals = vec![];
    for record in &log.projection().approvals.records {
        if record.wait.key.address != address {
            return Err(InputError::Stale);
        }
        approvals.push(record.view(!receipt.pending, now));
    }
    Ok(Report {
        observation: Observation {
            scope: address.scope,
            instance: address.instance,
            session_id: id.into(),
            seq: receipt.observed,
        },
        durable_seq: receipt.durable,
        approvals,
    })
}
