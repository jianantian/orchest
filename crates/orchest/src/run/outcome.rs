//! One root result per primary stream, shared by Rust and the bindings.
use super::{CancelReason, PendingRequest, RequestKind, RunHandle};
use crate::events::{RunFailureKind, RuntimeEvent};
use crate::model::StopReason;
use serde_json::Value;

/// The final root observation, after any supervised restarts. Independent of
/// whether an external effect succeeded or a host accepted the output.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum RunOutcome {
    /// Check the stop reason before treating truncated output as complete.
    Completed {
        output: Value,
        stop_reason: StopReason,
    },
    Failed {
        error: String,
        kind: RunFailureKind,
        diagnostic: Option<Box<crate::events::RunDiagnostic>>,
    },
    /// An absent cancellation reason can indicate supervisor exhaustion.
    Aborted {
        reason: Option<String>,
        cancel_reason: Option<CancelReason>,
    },
    /// Parked before first dispatch. Inspect the durable approval before continuing.
    WaitingForApproval { request: PendingRequest },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RunOutcomeError {
    #[error("the primary event relay has not finished")]
    Pending,
    #[error("the run ended without a root result")]
    Missing,
}

impl RunOutcome {
    pub(super) fn observe(last: &mut Option<Self>, event: &RuntimeEvent) {
        *last = match event {
            RuntimeEvent::RunRestarted { .. } => None,
            RuntimeEvent::RunCompleted {
                output,
                stop_reason,
            } => Some(Self::Completed {
                output: output.clone(),
                stop_reason: stop_reason.clone(),
            }),
            RuntimeEvent::RunFailed {
                error,
                kind,
                diagnostic,
            } => Some(Self::Failed {
                diagnostic: diagnostic.clone(),
                error: error.clone(),
                kind: *kind,
            }),
            RuntimeEvent::RunAborted {
                reason,
                cancel_reason,
            } => Some(Self::Aborted {
                reason: reason.clone(),
                cancel_reason: *cancel_reason,
            }),
            RuntimeEvent::RequestOpened { request }
                if request.kind.as_str() == RequestKind::DURABLE_APPROVAL
                    && request.payload.get("key").is_some() =>
            {
                Some(Self::WaitingForApproval {
                    request: request.clone(),
                })
            }
            _ => return,
        };
    }
}

impl From<RunOutcome> for RuntimeEvent {
    fn from(outcome: RunOutcome) -> Self {
        match outcome {
            RunOutcome::Completed {
                output,
                stop_reason,
            } => Self::RunCompleted {
                output,
                stop_reason,
            },
            RunOutcome::Failed {
                error,
                kind,
                diagnostic,
            } => Self::RunFailed {
                error,
                kind,
                diagnostic,
            },
            RunOutcome::Aborted {
                reason,
                cancel_reason,
            } => Self::RunAborted {
                reason,
                cancel_reason,
            },
            RunOutcome::WaitingForApproval { request } => Self::RequestOpened { request },
        }
    }
}

impl RunHandle {
    /// Read the root result without consuming the handle. Drain the primary
    /// receiver to EOF first. A secondary stream or a single failure event
    /// cannot establish completion. This never waits for channel capacity.
    pub fn outcome(&self) -> Result<RunOutcome, RunOutcomeError> {
        read(&self.result)
    }
}

fn read(
    result: &tokio::sync::watch::Receiver<Option<RunOutcome>>,
) -> Result<RunOutcome, RunOutcomeError> {
    let closed = result.has_changed().is_err();
    result.borrow().clone().ok_or(if closed {
        RunOutcomeError::Missing
    } else {
        RunOutcomeError::Pending
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::{RequestId, RequestTarget, RunId};

    #[test]
    fn restart_clears_the_attempt_and_only_durable_root_requests_pause() {
        let failed = RuntimeEvent::RunFailed {
            error: "retry".into(),
            kind: RunFailureKind::Other,
            diagnostic: None,
        };
        let mut last = None;
        RunOutcome::observe(&mut last, &failed);
        assert!(matches!(last, Some(RunOutcome::Failed { .. })));
        RunOutcome::observe(&mut last, &RuntimeEvent::RunRestarted { attempt: 1 });
        let child = RunId::new();
        RunOutcome::observe(
            &mut last,
            &RuntimeEvent::ChildRunEvent {
                child_run_id: child,
                run_depth: 1,
                event: Box::new(failed),
            },
        );
        assert!(last.is_none());
        let root = RunId::new();
        for (kind, payload, paused) in [
            (
                RequestKind::TOOL_APPROVAL,
                serde_json::json!({"key": 1}),
                false,
            ),
            (RequestKind::DURABLE_APPROVAL, serde_json::json!({}), false),
            (
                RequestKind::DURABLE_APPROVAL,
                serde_json::json!({"key": 1}),
                true,
            ),
        ] {
            let request = PendingRequest {
                id: RequestId::new(root, 1),
                run_id: root,
                kind: RequestKind::new(kind),
                payload,
                target: RequestTarget::Run,
            };
            RunOutcome::observe(&mut last, &RuntimeEvent::RequestOpened { request });
            assert_eq!(
                matches!(last, Some(RunOutcome::WaitingForApproval { .. })),
                paused
            );
        }
    }

    #[tokio::test]
    async fn relay_eof_without_terminal_is_missing() {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let (publish, result) = tokio::sync::watch::channel(None);
        let (mut primary, _) = crate::run::delivery::spawn_relay(publish, rx, 1, None);
        tx.send(RuntimeEvent::RunStarted {
            run_id: RunId::new(),
        })
        .await
        .unwrap();
        drop(tx);
        while primary.recv().await.is_some() {}
        assert!(matches!(read(&result), Err(RunOutcomeError::Missing)));
    }
}
