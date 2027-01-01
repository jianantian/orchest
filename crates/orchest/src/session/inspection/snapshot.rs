use super::{AttemptUsage, InspectionError, SessionInspection};
use crate::session::{SessionEvent, SessionMeta};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Equality precondition only. Does not confer authority or a writer lease.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observation {
    pub scope: String,
    pub session_id: String,
    pub instance: Uuid,
    pub seq: u64,
}

/// Trusted backend input. All fields, including optional attempt evidence,
/// must be from the same instance and prefix. Contains sensitive raw events.
pub struct Snapshot {
    pub meta: SessionMeta,
    pub events: Vec<SessionEvent>,
    pub identity: Option<(String, Uuid)>,
    pub durable_seq: Option<u64>,
    pub attempts: Vec<AttemptUsage>,
}

#[async_trait::async_trait]
pub trait SessionReader: Send + Sync {
    /// Return ReadConflict if one coherent prefix cannot be established.
    async fn snapshot(&self, id: &str) -> Result<Snapshot, InspectionError>;
}

pub async fn inspect_session(
    reader: &dyn SessionReader,
    id: &str,
) -> Result<SessionInspection, InspectionError> {
    inspect_session_with(reader, id, None).await
}
pub async fn inspect_session_with(
    reader: &dyn SessionReader,
    id: &str,
    current: Option<&super::ExecutionDescription>,
) -> Result<SessionInspection, InspectionError> {
    let s = reader.snapshot(id).await?;
    let mut r = SessionInspection::compare_events(id, &s.meta, s.events, current)?;
    if s.durable_seq.is_some_and(|n| n > r.observed_seq) {
        return Err(InspectionError::ReadConflict);
    }
    r.durable_seq = s.durable_seq;
    if let Some((scope, instance)) = s.identity {
        if scope.is_empty() || instance.is_nil() {
            return Err(InspectionError::ReadConflict);
        }
        r.observation = Some(Observation {
            scope,
            session_id: id.into(),
            instance,
            seq: r.observed_seq,
        });
        if let Some(step) = r.open_step_seq {
            r.usage.attach(instance, r.start_seq, step, s.attempts);
        }
    }
    Ok(r)
}

impl Snapshot {
    pub(crate) fn into_checked_log(
        self,
        id: &str,
        condition: &Observation,
    ) -> Result<crate::session::SessionLog, crate::session::SessionError> {
        use crate::session::{SessionError, SessionLog};
        let (scope, instance) = self.identity.ok_or(SessionError::UnsupportedCondition)?;
        self.meta.check_schema()?;
        if scope.is_empty()
            || instance.is_nil()
            || condition.scope != scope
            || condition.instance != instance
            || condition.session_id != id
            || self.meta.session_id != id
            || self.events.len() as u64 != condition.seq
            || self.events.is_empty()
        {
            return Err(SessionError::StaleObservation);
        }
        // Reject malformed input even when a caller constructed the condition manually.
        SessionInspection::from_events(id, &self.meta, self.events.clone())
            .map_err(|_| SessionError::StaleObservation)?;
        SessionLog::from_events(self.events)
    }
}
