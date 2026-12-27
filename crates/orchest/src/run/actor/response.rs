//! One adapter attempt owns its forwarding task and its permission to publish.
//! Neither survives a retry. Already queued events are historical observations.
#[cfg(feature = "session-evidence")]
use super::AttemptObservation;
use super::{primary, CancelToken, EventSink, ModelResponse, RuntimeEvent};
use crate::{events::MessageDelta, model::ModelStreamChunk, run::context::Validity};
use tokio::sync::mpsc;
use tokio_util::task::AbortOnDropHandle;

#[derive(Clone)]
pub(super) struct ResponseGuard {
    pub(super) cancel: CancelToken,
    pub(super) validity: Validity,
}

impl ResponseGuard {
    pub(super) fn allows_output(&self) -> bool {
        !self.cancel.is_cancelled() && !self.validity.invalid()
    }

    pub(super) async fn end_message(
        &self,
        subs: &[EventSink],
        message_id: String,
        response: Option<&ModelResponse>,
    ) {
        crate::events::deliver_with(subs, || {
            let visible = response.filter(|_| self.allows_output());
            RuntimeEvent::MessageEnded {
                message_id: message_id.clone(),
                content: visible.map_or_else(Vec::new, |r| r.content.clone()),
                stop_reason: visible.map(|r| r.stop_reason.clone()),
            }
        })
        .await;
    }

    pub(super) fn stream_channel(
        self,
        subs: &[EventSink],
        message_id: &str,
        #[cfg(feature = "session-evidence")] attempt: Option<AttemptObservation>,
    ) -> (mpsc::Sender<ModelStreamChunk>, AbortOnDropHandle<()>) {
        let (stream_tx, mut stream_rx) = mpsc::channel::<ModelStreamChunk>(64);
        let event_tx_clone = primary(subs).clone();
        let message_id = message_id.to_string();
        let forward_task = tokio::spawn(async move {
            #[cfg(feature = "session-evidence")]
            let (mut chunks, mut text_chunks, mut in_band_error) = (0_u64, 0_u64, false);
            while let Some(chunk) = stream_rx.recv().await {
                #[cfg(feature = "session-evidence")]
                if let Some(attempt) = &attempt {
                    chunks = chunks.saturating_add(1);
                    if matches!(chunk, ModelStreamChunk::Text { .. }) {
                        text_chunks = text_chunks.saturating_add(1);
                    }
                    in_band_error |= matches!(chunk, ModelStreamChunk::Error { .. });
                    attempt.observe_stream(&chunk, chunks, text_chunks);
                }
                if !self.allows_output() {
                    continue;
                }
                let update =
                    MessageDelta::from_stream(&chunk).map(|delta| RuntimeEvent::MessageUpdated {
                        message_id: message_id.clone(),
                        delta,
                    });
                for event in
                    std::iter::once(RuntimeEvent::ModelStreamChunk { delta: chunk }).chain(update)
                {
                    // Lossless: a slow host makes the model stream wait.
                    let Ok(permit) = event_tx_clone.reserve().await else {
                        break;
                    };
                    // Recheck after backpressure. Drain the adapter so it can
                    // still report usage, without forwarding any more content.
                    if !self.allows_output() {
                        break;
                    }
                    permit.send(event);
                }
            }
            #[cfg(feature = "session-evidence")]
            if let Some(attempt) = &attempt {
                attempt.stream_closed(chunks, text_chunks, in_band_error);
            }
        });
        (stream_tx, AbortOnDropHandle::new(forward_task))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{ContentBlock, StopReason, TokenUsage},
        run::{cancel::Cancellation, context::ContextConfig},
    };
    use std::sync::Arc;

    #[tokio::test]
    async fn message_end_rechecks_before_each_enqueue() {
        for revoke in [false, true] {
            let config = ContextConfig::authorized();
            let guard = ResponseGuard {
                cancel: CancelToken::new(),
                validity: Validity::new(&config, None),
            };
            let (tx, mut primary) = mpsc::channel(1);
            let (watch, secondary) = mpsc::channel(1);
            let seq = Arc::default();
            tx.try_send(RuntimeEvent::ModelCallStarted { step: 1 })
                .unwrap();
            let sinks = [
                EventSink::primary(tx, Arc::clone(&seq)),
                EventSink::secondary(watch, 1, seq),
            ];
            let response = ModelResponse {
                content: vec![ContentBlock::Text("private".into())],
                stop_reason: StopReason::EndTurn,
                usage: TokenUsage::default(),
                option_adjustments: vec![],
            };
            let send = guard.end_message(&sinks, "msg".into(), Some(&response));
            tokio::pin!(send);
            // Poll through the first actual wait, independent of scheduling.
            assert!(futures_util::poll!(&mut send).is_pending());
            if revoke {
                config.revoke();
            } else {
                guard.cancel.cancel(Cancellation::user());
            }
            primary.recv().await.unwrap();
            send.await;
            for mut rx in [primary, secondary] {
                assert!(matches!(rx.recv().await,
                    Some(RuntimeEvent::MessageEnded { message_id, content, stop_reason: None })
                    if message_id == "msg" && content.is_empty()));
            }
        }
    }
}
