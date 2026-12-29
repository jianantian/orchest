//! Host-side example for Orchest 0.10.0. One collector and private output per process.
use orchest::{events::RuntimeEvent, model::StopReason, run::RunOutcome};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io,
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};
use tempfile::NamedTempFile;

#[derive(Default, Clone)]
struct Counts {
    started: u64,
    active: u64,
    outcomes: BTreeMap<&'static str, BTreeMap<&'static str, u64>>,
    retries: u64,
    dispatches: u64,
    compactions: u64,
    with_gaps: u64,
    write_errors: u64,
}

#[derive(Clone)]
pub struct Feedback {
    sdk: [u32; 3],
    synthetic: bool,
    counters: Arc<Mutex<Counts>>,
}

#[must_use]
pub struct Observation {
    owner: Feedback,
    root: &'static str,
    decision: &'static str,
    retries: u64,
    dispatches: u64,
    compactions: u64,
    gap: bool,
}

impl Feedback {
    pub fn new(sdk: [u32; 3], synthetic: bool) -> Self {
        Self {
            sdk,
            synthetic,
            counters: Arc::default(),
        }
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, Counts> {
        self.counters.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Call once at admission, never once per model attempt or result read.
    pub fn begin(&self) -> Observation {
        let mut counts = self.counts();
        counts.started += 1;
        counts.active += 1;
        Observation {
            owner: self.clone(),
            root: "unknown",
            decision: "unassessed",
            retries: 0,
            dispatches: 0,
            compactions: 0,
            gap: false,
        }
    }

    pub fn snapshot(&self) -> Value {
        let c = self.counts().clone();
        json!({
            "schema": 1, "sdk": self.sdk, "synthetic": self.synthetic,
            "started": c.started, "active": c.active,
            "outcomes": c.outcomes, "write_errors": c.write_errors,
            "events": {
                "model_retries": c.retries, "tool_dispatches": c.dispatches,
                "compactions": c.compactions, "runs_with_gap": c.with_gaps,
            }
        })
    }

    /// Opt in at host startup. The host supplies an exclusive path in a private directory.
    pub fn publish(&self, path: PathBuf, period: Duration) -> io::Result<Publisher> {
        if period.is_zero() {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let path = std::path::absolute(path)?;
        let (stop, rx) = mpsc::channel::<()>();
        let feedback = self.clone();
        let worker = thread::Builder::new().spawn(move || {
            let write = || -> io::Result<()> {
                let mut tmp = NamedTempFile::new_in(
                    path.parent().unwrap_or_else(|| std::path::Path::new(".")),
                )?;
                serde_json::to_writer(&mut tmp, &feedback.snapshot())?;
                tmp.persist(&path)?;
                Ok(())
            };
            loop {
                let exiting = !matches!(
                    rx.recv_timeout(period),
                    Err(mpsc::RecvTimeoutError::Timeout)
                );
                let result = write();
                if result.is_err() {
                    feedback.counts().write_errors += 1;
                }
                if exiting {
                    return result;
                }
            }
        })?;
        Ok(Publisher { stop, worker })
    }
}

pub struct Publisher {
    stop: mpsc::Sender<()>,
    worker: thread::JoinHandle<io::Result<()>>,
}

impl Publisher {
    /// Join only during orderly host shutdown, outside the request path.
    pub fn close(self) -> io::Result<()> {
        drop(self.stop);
        self.worker
            .join()
            .map_err(|_| io::Error::other("feedback worker stopped"))?
    }
}

impl Observation {
    /// Observe the existing primary stream without copying payloads or descending into children.
    pub fn observe(&mut self, event: &RuntimeEvent) {
        match event {
            RuntimeEvent::ModelRetry { .. } => self.retries += 1,
            RuntimeEvent::ToolDispatched { .. } => self.dispatches += 1,
            RuntimeEvent::ContextCompacted { .. } => self.compactions += 1,
            RuntimeEvent::EventsDropped { .. } => self.gap = true,
            _ => {}
        }
    }

    /// Consume this observation exactly once. None means the host has no verdict.
    pub fn finish(mut self, outcome: Option<&RunOutcome>, accepted: Option<bool>) {
        self.root = match outcome {
            Some(RunOutcome::Completed {
                stop_reason: StopReason::EndTurn,
                ..
            }) => "end_turn",
            Some(RunOutcome::Completed {
                stop_reason: StopReason::MaxTokens,
                ..
            }) => "truncated",
            Some(RunOutcome::Completed { .. }) => "other_stop",
            Some(RunOutcome::Failed { .. }) => "failed",
            Some(RunOutcome::Aborted {
                cancel_reason: Some(_),
                ..
            }) => "cancelled",
            Some(RunOutcome::Aborted { .. }) => "aborted",
            Some(RunOutcome::WaitingForApproval { .. }) => "waiting",
            _ => "unknown",
        };
        self.decision = match accepted {
            Some(true) => "accepted",
            Some(false) => "rejected",
            None => "unassessed",
        };
    }
}

impl Drop for Observation {
    fn drop(&mut self) {
        // An early return or dropped future keeps its place in the denominator.
        let mut c = self.owner.counts();
        c.active -= 1;
        *c.outcomes
            .entry(self.root)
            .or_default()
            .entry(self.decision)
            .or_default() += 1;
        c.retries += self.retries;
        c.dispatches += self.dispatches;
        c.compactions += self.compactions;
        c.with_gaps += u64::from(self.gap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchest::run::{PendingRequest, RequestKind, RequestTarget};

    #[test]
    fn missing_and_waiting_are_distinct_and_payloads_stay_out() {
        let feedback = Feedback::new([0, 8, 0], true);
        let mut run = feedback.begin();
        run.observe(&RuntimeEvent::SubAgentEvent {
            parent_run_id: Default::default(),
            child_run_id: Default::default(),
            event: Box::new(RuntimeEvent::ModelRetry {
                attempt: 1,
                error: "secret".into(),
                next_delay: Duration::ZERO,
                diagnostic: None,
            }),
        });
        run.observe(&RuntimeEvent::EventsDropped {
            subscriber_id: 42,
            count: 3,
            from_seq: 1,
            to_seq: 3,
        });
        run.observe(&RuntimeEvent::ContextCompacted {
            removed_messages: 4,
            summary_tokens: 12,
        });
        drop(run);
        feedback.begin().finish(
            Some(&RunOutcome::WaitingForApproval {
                request: PendingRequest {
                    id: "secret".into(),
                    run_id: Default::default(),
                    kind: RequestKind::new("secret"),
                    payload: json!("secret"),
                    target: RequestTarget::Run,
                },
            }),
            None,
        );
        feedback.begin().finish(
            Some(&RunOutcome::Aborted {
                reason: Some("secret".into()),
                cancel_reason: None,
            }),
            None,
        );
        let report = feedback.snapshot();
        assert_eq!(
            report["outcomes"],
            json!({
                "unknown":{"unassessed":1}, "waiting":{"unassessed":1}, "aborted":{"unassessed":1}
            })
        );
        assert_eq!(report["events"]["runs_with_gap"], 1);
        assert_eq!(report["events"]["compactions"], 1);
        assert_eq!(report["events"]["model_retries"], 0);
        assert!(!report.to_string().contains("secret"));
    }

    #[test]
    fn concurrent_runs_and_periodic_snapshot_replacement() {
        let feedback = Feedback::new([0, 8, 0], true);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("summary.json");
        let active = feedback.begin();
        let writer = feedback
            .publish(path.clone(), Duration::from_millis(10))
            .unwrap();
        let read = || serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !path.exists() {
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(read()["active"], 1);
        thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..250 {
                        drop(feedback.begin());
                    }
                });
            }
        });
        drop(active);
        writer.close().unwrap();
        assert_eq!(read(), feedback.snapshot());
        assert_eq!(read()["started"], 2001);
        assert_eq!(read()["active"], 0);
        assert_eq!(read()["outcomes"]["unknown"]["unassessed"], 2001);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_sink_cannot_change_the_result_or_overwrite_a_directory() {
        let feedback = Feedback::new([0, 8, 0], true);
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("occupied");
        std::fs::create_dir(&destination).unwrap();
        let writer = feedback
            .publish(destination.clone(), Duration::from_secs(60))
            .unwrap();
        let root = RunOutcome::Completed {
            stop_reason: StopReason::MaxTokens,
            output: json!("secret"),
        };
        feedback.begin().finish(Some(&root), Some(true));
        assert!(writer.close().is_err());
        assert_eq!(feedback.snapshot()["write_errors"], 1);
        assert_eq!(feedback.snapshot()["outcomes"]["truncated"]["accepted"], 1);
        assert!(destination.is_dir());
    }
}
