use super::{Action, Clock, Decision, Fact, Key, View};
use crate::session::{
    input::{persistence, InputError},
    SessionError, SessionEventKind, SessionStore,
};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub key: Key,
    pub action: Action,
    /// Opaque audit reference assigned by the authenticated host.
    pub audit: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalError {
    #[error("approval unavailable")]
    Unsupported,
    #[error("session busy")]
    Busy,
    #[error("stale approval")]
    Stale,
    #[error("conflicting decision")]
    Conflict,
    #[error("approval expired")]
    Expired,
    #[error("approval closed")]
    Closed,
    #[error("durability unconfirmed")]
    Pending,
    #[error("invalid approval")]
    Invalid,
    #[error("storage unavailable")]
    Storage,
    #[error("invalid effective arguments")]
    Arguments,
}
use ApprovalError as E;
impl From<InputError> for E {
    fn from(e: InputError) -> Self {
        match e {
            InputError::Unsupported => E::Unsupported,
            InputError::Busy => E::Busy,
            InputError::Stale | InputError::Missing => E::Stale,
            InputError::Pending => E::Pending,
            _ => E::Storage,
        }
    }
}
impl From<SessionError> for E {
    fn from(e: SessionError) -> Self {
        InputError::from(e).into()
    }
}
/// Authorize the caller for this exact session and request before calling.
/// No model, tool registry, live run or argument store is needed.
pub async fn decide(store: &dyn SessionStore, reply: &Reply, clock: Clock) -> Result<View, E> {
    if !store.writable() || !store.reliable_inputs() || store.guarded_reader().is_none() {
        return Err(E::Unsupported);
    }
    let _lease = store
        .acquire_writer(&reply.key.address.session_id)
        .await?
        .ok_or(E::Unsupported)?;
    under_lease(store, reply, clock).await
}
pub(crate) async fn under_lease(
    store: &dyn SessionStore,
    reply: &Reply,
    clock: Clock,
) -> Result<View, E> {
    let id = &reply.key.address.session_id;
    if reply.audit.trim().is_empty() {
        return Err(E::Invalid);
    }
    for _ in 0..3 {
        let (receipt, mut log) = persistence::load(store, id, Some(&reply.key.address)).await?;
        if receipt.pending {
            return Err(E::Pending);
        }
        let approvals = &log.projection().approvals;
        let r = approvals
            .records
            .iter()
            .find(|r| r.wait.key == reply.key)
            .ok_or(E::Stale)?;
        let now = clock();
        if reply.action == Action::Cancel {
            if r.cancellation.is_some() {
                return Ok(r.view(true, now));
            }
            if r.decision.is_some() && !r.approved() {
                return Err(E::Closed);
            }
        } else if let Some(d) = &r.decision {
            return if d.action == reply.action {
                Ok(r.view(true, now))
            } else {
                Err(E::Conflict)
            };
        }
        if r.result.is_some()
            || r.dispatch.is_some()
            || r.cancellation.is_some()
            || approvals.current() != Some(r)
        {
            return Err(E::Closed);
        }
        let at_ms = now.ok_or(E::Unsupported)?;
        if at_ms >= r.wait.expires_ms {
            return Err(E::Expired);
        }
        let d = Decision {
            key: reply.key.clone(),
            action: reply.action,
            at_ms,
            audit: reply.audit.clone(),
        };
        log.append(SessionEventKind::ApprovalV1 {
            fact: Fact::Decision(d),
        });
        let updated = &log.projection().approvals;
        if updated.invalid {
            return Err(E::Invalid);
        }
        match store.append(id, log.unpersisted()).await {
            Err(SessionError::SequenceConflict { .. }) => continue,
            Err(_) => return Err(E::Pending),
            Ok(()) => store.flush(id).await.map_err(|_| E::Pending)?,
        }
        return Ok(updated.current().ok_or(E::Invalid)?.view(true, now));
    }
    Err(E::Busy)
}
