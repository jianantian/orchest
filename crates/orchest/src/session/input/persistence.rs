use super::{Address, Fact, InputError as E, State, Status, Submission};
use crate::session::{
    inspection::InspectionError, SessionError, SessionEventKind as K, SessionLog, SessionStore,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Inspect,
    Query(String),
    Submit(Submission),
    Withdraw(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    pub address: Address,
    pub observed: u64,
    pub durable: Option<u64>,
    pub active: Option<u64>,
    pub status: Option<Status>,
    pub pending: bool,
}

impl From<SessionError> for E {
    fn from(e: SessionError) -> Self {
        match e {
            SessionError::WriterConflict(_) => Self::Busy,
            SessionError::UnsupportedCondition => Self::Unsupported,
            SessionError::StaleObservation => Self::Stale,
            SessionError::NotFound(_) => Self::Missing,
            _ => Self::Storage,
        }
    }
}
pub(crate) async fn load(
    store: &dyn SessionStore,
    id: &str,
    expected: Option<&Address>,
) -> Result<(Receipt, SessionLog), E> {
    if !store.reliable_inputs() {
        return Err(E::Unsupported);
    }
    let snapshot = store.input_snapshot(id).await.map_err(|e| match e {
        InspectionError::SessionMissing => E::Missing,
        InspectionError::CorruptLog => E::Corrupt,
        _ => E::Storage,
    })?;
    let (scope, instance) = snapshot.identity.ok_or(E::Unsupported)?;
    if scope.is_empty() || instance.is_nil() {
        return Err(E::Unsupported);
    }
    let address = Address {
        scope,
        instance,
        session_id: id.into(),
    };
    if snapshot.meta.session_id != id || expected.is_some_and(|a| a != &address) {
        return Err(E::Stale);
    }
    snapshot.meta.check_schema().map_err(|_| E::Corrupt)?;
    let log = SessionLog::from_events(snapshot.events).map_err(|_| E::Corrupt)?;
    let observed = log.next_seq() - 1;
    if observed == 0 || !matches!(log.events()[0].kind, K::RunStarted { .. }) {
        return Err(E::Missing);
    }
    let durable = snapshot.durable_seq;
    if durable.is_some_and(|d| d > observed) {
        return Err(E::Corrupt);
    }
    let pending = durable != Some(observed);
    Ok((
        Receipt {
            address,
            observed,
            durable,
            pending,
            active: if pending {
                None
            } else {
                log.projection().inputs.work()
            },
            status: None,
        },
        log,
    ))
}

/// Host authorizes the session before calling. Only Inspect can omit the address.
/// Offline writes never create a session or start a worker.
pub async fn request(
    store: &dyn SessionStore,
    id: &str,
    address: Option<&Address>,
    cmd: Command,
) -> Result<Receipt, E> {
    if !store.reliable_inputs() {
        return Err(E::Unsupported);
    }
    let _lease = if matches!(cmd, Command::Submit(_) | Command::Withdraw(_)) {
        if !store.writable() || store.guarded_reader().is_none() {
            return Err(E::Unsupported);
        }
        Some(store.acquire_writer(id).await?.ok_or(E::Unsupported)?)
    } else {
        None
    };
    execute(store, id, address, &cmd, false).await
}

pub(crate) async fn execute(
    store: &dyn SessionStore,
    id: &str,
    address: Option<&Address>,
    cmd: &Command,
    online: bool,
) -> Result<Receipt, E> {
    if address.is_none() && !matches!(cmd, Command::Inspect) {
        return Err(E::Stale);
    }
    for _ in 0..3 {
        let (mut r, mut log) = load(store, id, address).await?;
        let inputs = &log.projection().inputs;
        let key = match cmd {
            Command::Inspect => return Ok(r),
            Command::Submit(s) => &s.id,
            Command::Query(k) | Command::Withdraw(k) => k,
        };
        let known = inputs.records.get(key);
        // Never expose an unconfirmed transition as a terminal result.
        if r.pending {
            if let (Command::Submit(s), Some((old, _))) = (cmd, known) {
                s.is_new(Some(old), None)?;
            }
            return Ok(r);
        }
        r.status = known.map(|v| v.1.clone());
        let fact = match cmd {
            Command::Submit(input) => {
                if !input.is_new(
                    known.map(|v| &v.0),
                    if online || log.projection().approvals.current().is_some() {
                        r.active
                    } else {
                        None
                    },
                )? {
                    return Ok(r);
                }
                Fact::Accepted {
                    input: input.clone(),
                    checksum: input.checksum()?,
                }
            }
            Command::Withdraw(id) => match r.status.as_ref().ok_or(E::Missing)?.state {
                State::Withdrawn => return Ok(r),
                State::Accepted => Fact::Withdrawn { id: id.clone() },
                _ if r.status.as_ref().is_some_and(|s| s.included.is_some()) => {
                    return Err(E::Included)
                }
                _ => return Err(E::Closed),
            },
            _ => return r.status.is_some().then_some(r).ok_or(E::Missing),
        };
        log.append(K::InputV1 { fact });
        match store.append(id, log.unpersisted()).await {
            Err(SessionError::SequenceConflict { .. }) => continue,
            Err(_) => return Err(E::Pending),
            Ok(()) => (),
        }
        r.observed = log.next_seq() - 1;
        if store.flush(id).await.is_err() {
            r.status = None;
            r.pending = true;
            return Ok(r);
        }
        r.durable = Some(r.observed);
        r.status = log.projection().inputs.status(key).cloned();
        return Ok(r);
    }
    Err(E::Busy)
}
