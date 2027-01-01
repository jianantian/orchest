//! Producer-side milestones, relative to the start of a single call. Never
//! accept event bodies, user-controlled keys or provider strings as labels.
use orchest_protocol::{CapabilityEventExt, LifecycleEvent, StreamEvent, TranscriptStability};
use serde_json::json;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
};
use tokio::{sync::mpsc, time::Instant};

#[derive(Clone, Default)]
pub(super) struct Trace(Option<Arc<Clock>>);

struct Clock {
    start: Instant,
    marks: Mutex<BTreeMap<&'static str, u64>>,
}

impl Trace {
    pub(super) fn new(enabled: bool) -> Self {
        Self(enabled.then(|| {
            Arc::new(Clock {
                start: Instant::now(),
                marks: Mutex::default(),
            })
        }))
    }

    pub(super) fn mark(&self, key: &'static str) {
        let Some(clock) = &self.0 else { return };
        let ms = clock.start.elapsed().as_millis() as u64;
        let mut marks = clock.marks.lock().unwrap_or_else(PoisonError::into_inner);
        if key.starts_with("first_") {
            marks.entry(key).or_insert(ms);
        } else {
            marks.insert(key, ms);
        }
    }

    pub(super) async fn observe(&self, event: &StreamEvent, tx: &mpsc::Sender<StreamEvent>) {
        if self.0.is_none() {
            return;
        }
        match event {
            StreamEvent::Transcript { stability, .. } => {
                self.mark("first_text_ms");
                if *stability == TranscriptStability::Committed {
                    self.mark("last_commit_ms");
                }
            }
            StreamEvent::Lifecycle(LifecycleEvent::SessionClosed)
            | StreamEvent::Error { fatal: true, .. } => self.finish(tx).await,
            _ => {}
        }
    }

    pub(super) async fn finish(&self, tx: &mpsc::Sender<StreamEvent>) {
        let Some(clock) = &self.0 else { return };
        if clock
            .marks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key("terminal_ms")
        {
            return;
        }
        let elapsed = clock.start.elapsed().as_millis() as u64;
        // Reserve before marking as emitted. If a deadline interrupts a full
        // queue the supervisor can still deliver the single summary.
        let Ok(slot) = tx.reserve().await else { return };
        let mut marks = clock.marks.lock().unwrap_or_else(PoisonError::into_inner);
        if marks.contains_key("terminal_ms") {
            return;
        }
        marks.insert("terminal_ms", elapsed);
        slot.send(StreamEvent::Extension(CapabilityEventExt::Asr(json!({
            "type":"stream_diagnostics", "elapsed_ms": *marks
        }))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn summary_is_opt_in_and_does_not_capture_payloads_or_invent_stages() {
        let (tx, mut rx) = mpsc::channel(4);
        let closed = StreamEvent::Lifecycle(LifecycleEvent::SessionClosed);
        Trace::default().observe(&closed, &tx).await;
        assert!(rx.try_recv().is_err());
        let trace = Trace::new(true);
        for (i, stability) in [
            TranscriptStability::Provisional,
            TranscriptStability::Committed,
        ]
        .into_iter()
        .enumerate()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
            trace
                .observe(
                    &StreamEvent::Transcript {
                        text: format!("private-{i}"),
                        stability,
                        segment: None,
                    },
                    &tx,
                )
                .await;
        }
        trace.observe(&closed, &tx).await;
        trace.finish(&tx).await;
        let StreamEvent::Extension(CapabilityEventExt::Asr(data)) = rx.recv().await.unwrap() else {
            panic!()
        };
        assert_eq!(
            data,
            json!({"type":"stream_diagnostics","elapsed_ms":{
                "first_text_ms":10,"last_commit_ms":20,"terminal_ms":20
            }})
        );
        assert!(rx.try_recv().is_err());
    }
}
