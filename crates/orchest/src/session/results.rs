//! Read terminal records from a single confirmed Session prefix.
//! Authorize access to output bodies first. An address is not a capability.
use super::inspection::{InspectionError, Snapshot};
use super::{log::check_sequence, Address, SessionEventKind as K, SessionProjection, SessionStore};
use crate::{events::RunFailureKind, model::StopReason, run::CancelReason};
use serde::{Deserialize, Serialize};

/// Event positions, not result indexes. Use a receipt's address, or bind to
/// the identity of a previously authorized observation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResultQuery {
    pub address: Address,
    /// Exclusive lower bound. Defaults to zero.
    #[serde(default)]
    pub after: u64,
    /// Inclusive upper bound. Defaults to the proven durable position.
    pub through: Option<u64>,
}

impl ResultQuery {
    pub fn new(address: Address) -> Self {
        Self {
            address,
            after: 0,
            through: None,
        }
    }
}

/// Advance the consumer checkpoint to the returned upper bound only after
/// saving the results. An empty range of results can still advance it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommittedResults {
    pub address: Address,
    pub through: u64,
    pub results: Vec<CommittedResult>,
}

/// Identified by the containing address and terminal event position.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommittedResult {
    pub seq: u64,
    /// Most recent RunStarted. Multiple results can share this position.
    pub start_seq: u64,
    /// Recorded work origin, if any. May precede a resumed launch.
    pub work_seq: Option<u64>,
    pub outcome: ResultOutcome,
}

/// Only committed terminal events. No waiting state or raw failure text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ResultOutcome {
    Completed {
        output: serde_json::Value,
        stop_reason: StopReason,
    },
    Failed {
        failure_kind: RunFailureKind,
    },
    Aborted {
        cancel_reason: Option<CancelReason>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ResultReadError {
    #[error("invalid result query")]
    Invalid,
    #[error("stale session address")]
    Stale,
    #[error("session identity unavailable")]
    Unsupported,
    #[error("requested position not confirmed")]
    Unconfirmed,
    #[error(transparent)]
    #[serde(untagged)]
    Inspection(#[from] InspectionError),
}

/// Read without creating a session, acquiring a writer, flushing or resuming.
/// The backend must provide a coherent snapshot with identity and durability.
/// The snapshot path can load all history even for a narrow range.
pub async fn read_results(
    store: &dyn SessionStore,
    query: &ResultQuery,
) -> Result<CommittedResults, ResultReadError> {
    if query.through.is_some_and(|end| end < query.after) {
        return Err(ResultReadError::Invalid);
    }
    let snapshot = store.input_snapshot(&query.address.session_id).await?;
    collect(snapshot, query)
}

fn collect(snapshot: Snapshot, query: &ResultQuery) -> Result<CommittedResults, ResultReadError> {
    let address = &query.address;
    let events = prefix(&snapshot, address, Prefix::Durable(query.through))?;
    let through = events.len() as u64;
    if query.after > through {
        return Err(ResultReadError::Unconfirmed);
    }
    let mut results = Vec::new();
    project(events, |event, start_seq, work_seq| {
        if event.seq > query.after {
            if let Some(outcome) = ResultOutcome::from_terminal(&event.kind) {
                results.push(CommittedResult {
                    seq: event.seq,
                    start_seq,
                    work_seq,
                    outcome,
                });
            }
        }
    })?;
    Ok(CommittedResults {
        address: address.clone(),
        through,
        results,
    })
}

pub(crate) enum Prefix {
    Durable(Option<u64>),
    #[cfg(feature = "atif")]
    Observed(u64),
}

pub(crate) fn prefix<'a>(
    snapshot: &'a Snapshot,
    address: &Address,
    range: Prefix,
) -> Result<&'a [super::SessionEvent], ResultReadError> {
    use InspectionError::{CorruptLog, UnsupportedSchema};
    use ResultReadError::{Stale, Unconfirmed, Unsupported};

    let (scope, instance) = snapshot.identity.as_ref().ok_or(Unsupported)?;
    if scope.is_empty() || instance.is_nil() {
        return Err(Unsupported);
    }
    if scope != &address.scope
        || *instance != address.instance
        || snapshot.meta.session_id != address.session_id
    {
        return Err(Stale);
    }
    snapshot
        .meta
        .check_schema()
        .map_err(|_| UnsupportedSchema)?;
    let observed = snapshot.events.len() as u64;
    if snapshot.durable_seq.is_some_and(|end| end > observed) {
        return Err(CorruptLog.into());
    }
    let through = match range {
        Prefix::Durable(end) => {
            let durable = snapshot.durable_seq.ok_or(Unconfirmed)?;
            let end = end.unwrap_or(durable);
            if end > durable {
                return Err(Unconfirmed);
            }
            end
        }
        #[cfg(feature = "atif")]
        Prefix::Observed(end) if end <= observed => end,
        #[cfg(feature = "atif")]
        Prefix::Observed(_) => return Err(Unconfirmed),
    };
    let events = &snapshot.events[..through as usize];
    check_sequence(1, events).map_err(|_| CorruptLog)?;
    if events
        .first()
        .is_some_and(|e| !matches!(e.kind, K::RunStarted { .. }))
    {
        return Err(CorruptLog.into());
    }

    Ok(events)
}

// Callers only publish the accumulated output after the entire fold succeeds.
pub(crate) fn project<'a>(
    events: &'a [super::SessionEvent],
    mut visit: impl FnMut(&'a super::SessionEvent, u64, Option<u64>),
) -> Result<(), ResultReadError> {
    use InspectionError::CorruptLog;
    // Fold the prefix even for incremental reads. Work can span a restart
    // or a checkpoint. Inspect its origin before the terminal clears it.
    // Approval validation also needs the tool ledger and open step from before the
    // first wait. Without approval facts, only the input state machine is needed.
    let needs_approval_history = events
        .iter()
        .any(|e| matches!(e.kind, K::ApprovalV1 { .. }));
    let mut projection = SessionProjection::default();
    let mut start_seq = 0;
    for event in events {
        match event.kind {
            K::RunStarted { .. } => start_seq = event.seq,
            K::StepEnded { step: u32::MAX, .. } => return Err(CorruptLog.into()),
            _ => {}
        }
        visit(event, start_seq, projection.inputs.work());
        if needs_approval_history {
            projection.apply(event);
            if projection.inputs.invalid || projection.approvals.invalid {
                return Err(CorruptLog.into());
            }
        } else {
            projection.inputs.apply(event).map_err(|_| CorruptLog)?;
        }
    }
    Ok(())
}

impl ResultOutcome {
    fn from_terminal(kind: &K) -> Option<Self> {
        match kind {
            K::RunEnded {
                output,
                stop_reason,
            } => Some(Self::Completed {
                output: output.clone(),
                stop_reason: stop_reason.clone(),
            }),
            K::RunFailed { kind, .. } => Some(Self::Failed {
                failure_kind: *kind,
            }),
            K::RunAborted { cancel_reason, .. } => Some(Self::Aborted {
                cancel_reason: *cancel_reason,
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        run::RunId,
        session::{input::Fact, SessionLog, SessionMeta},
    };
    use serde_json::json;

    fn sample(durable_seq: Option<u64>) -> (Snapshot, ResultQuery) {
        let address = Address {
            scope: "test".into(),
            instance: uuid::Uuid::new_v4(),
            session_id: "s".into(),
        };
        let mut log = SessionLog::new();
        let start = K::RunStarted {
            run_id: RunId::new(),
            agent_name: "test".into(),
        };
        log.append(start.clone());
        log.append(K::InputV1 { fact: Fact::Start });
        log.append(start);
        log.append(K::RunEnded {
            output: json!(null),
            stop_reason: StopReason::MaxTokens,
        });
        let snapshot = Snapshot {
            meta: SessionMeta::new("s", "test"),
            identity: Some((address.scope.clone(), address.instance)),
            durable_seq,
            events: log.events().to_vec(),
            attempts: vec![],
        };
        (snapshot, ResultQuery::new(address))
    }

    #[test]
    fn observed_output_is_not_committed_until_confirmed() {
        let (s, q) = sample(None);
        assert_eq!(collect(s, &q), Err(ResultReadError::Unconfirmed));
        let (s, q) = sample(Some(3));
        let page = collect(s, &q).unwrap();
        assert!(page.results.is_empty());
        assert_eq!(page.through, 3);
        let (s, mut q) = sample(Some(3));
        q.through = Some(4);
        assert_eq!(collect(s, &q), Err(ResultReadError::Unconfirmed));
        let (s, mut q) = sample(Some(4));
        q.after = 3;
        let page = collect(s, &q).unwrap();
        assert_eq!(
            page.results,
            vec![CommittedResult {
                seq: 4,
                start_seq: 3,
                work_seq: Some(2),
                outcome: ResultOutcome::Completed {
                    output: json!(null),
                    stop_reason: StopReason::MaxTokens
                }
            }]
        );
    }

    #[test]
    fn rejects_bad_snapshots_and_preserves_inspection_codes() {
        use InspectionError::{CorruptLog, UnsupportedSchema};
        use ResultReadError::{Inspection, Unsupported};
        let (mut s, q) = sample(Some(4));
        s.identity = None;
        assert_eq!(collect(s, &q), Err(Unsupported));
        let (mut s, q) = sample(Some(4));
        s.meta.schema_version = "future".into();
        assert_eq!(collect(s, &q), Err(Inspection(UnsupportedSchema)));
        let (s, q) = sample(Some(5));
        assert_eq!(collect(s, &q), Err(Inspection(CorruptLog)));
        let (mut s, q) = sample(Some(4));
        s.events[2].seq = 4;
        assert_eq!(collect(s, &q), Err(Inspection(CorruptLog)));
        let (mut s, q) = sample(Some(4));
        s.events[2].kind = K::InputV1 { fact: Fact::Start };
        assert_eq!(collect(s, &q), Err(Inspection(CorruptLog)));
        let e = Inspection(CorruptLog);
        assert_eq!(
            serde_json::from_value::<ResultReadError>(serde_json::to_value(e).unwrap()).unwrap(),
            e
        );
    }
}
