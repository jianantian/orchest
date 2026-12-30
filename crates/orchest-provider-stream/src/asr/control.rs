//! One supervisor per ASR stream. The socket lives in the selected future,
//! not in a detached child, so dropping that future also interrupts a blocked write.
use super::diagnostics::Trace;
use crate::metering::VoiceMeter;
use orchest_protocol::{
    ErrorCode, ProtocolError, RealtimeHandle, StreamCancellation, StreamEvent,
    StreamingTranscribeRequest,
};
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::sync::{mpsc, Notify};

#[derive(Default, Deserialize)]
struct Options {
    #[serde(default)]
    diagnostics: bool,
    #[serde(default)]
    timing: bool,
    startup_timeout_ms: Option<u64>,
    finish_timeout_ms: Option<u64>,
}

#[derive(Default)]
pub(super) struct Control {
    pub(super) trace: Trace,
    options: Options,
    cancellation: StreamCancellation,
    provider: String,
    model: String,
}

pub(super) async fn open<F: Future<Output = Result<RealtimeHandle, ProtocolError>>>(
    mut request: StreamingTranscribeRequest,
    provider: &str,
    model: &str,
    connect: impl FnOnce(StreamingTranscribeRequest, Control) -> F,
) -> Result<RealtimeHandle, ProtocolError> {
    let options: Options = request
        .options
        .as_object_mut()
        .and_then(|o| o.remove("orchest_stream"))
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| ProtocolError::new(ErrorCode::InvalidRequest, format!("orchest_stream: {e}")))?
        .unwrap_or_default();
    let startup = options.startup_timeout_ms;
    let cancellation = StreamCancellation::default();
    let future = connect(
        request,
        Control {
            trace: Trace::new(options.diagnostics),
            options,
            cancellation: cancellation.clone(),
            provider: provider.into(),
            model: model.into(),
        },
    );
    let mut handle = match startup {
        Some(ms) => tokio::time::timeout(Duration::from_millis(ms), future)
            .await
            .map_err(|_| {
                ProtocolError::new(ErrorCode::Timeout, "ASR startup timed out")
                    .with_provider(provider)
                    .with_model(model)
            })??,
        None => future.await?,
    };
    handle.events = handle.events.with_cancellation(cancellation);
    Ok(handle)
}

/// Direct replay drivers can still supply an ordinary event sender.
pub struct Output {
    pub(super) timing: bool,
    pub(super) trace: Trace,
    tx: mpsc::Sender<StreamEvent>,
    finishing: Option<Arc<Notify>>,
}

impl From<mpsc::Sender<StreamEvent>> for Output {
    fn from(tx: mpsc::Sender<StreamEvent>) -> Self {
        Self {
            tx,
            timing: false,
            trace: Trace::default(),
            finishing: None,
        }
    }
}

impl Output {
    pub(super) fn audio_sent(&self) {
        self.trace.mark("first_audio_ms");
        self.trace.mark("last_audio_ms");
    }

    pub(super) fn finishing(&self) {
        self.trace.mark("input_drained_ms");
        if let Some(signal) = &self.finishing {
            signal.notify_one();
        }
    }

    pub(super) async fn send(
        &self,
        event: StreamEvent,
    ) -> Result<(), mpsc::error::SendError<StreamEvent>> {
        self.trace.observe(&event, &self.tx).await;
        self.tx.send(event).await
    }
}

impl Control {
    pub(super) fn spawn<F: Future<Output = ()> + Send + 'static>(
        self,
        tx: mpsc::Sender<StreamEvent>,
        mut meter: VoiceMeter,
        run: impl FnOnce(Output, VoiceMeter) -> F,
    ) {
        let finishing = self
            .options
            .finish_timeout_ms
            .map(|_| Arc::new(Notify::new()));
        let aborted = Arc::new(AtomicBool::new(false));
        meter.aborted = Some(aborted.clone());
        let driver = run(
            Output {
                timing: self.options.timing,
                trace: self.trace.clone(),
                tx: tx.clone(),
                finishing: finishing.clone(),
            },
            meter,
        );
        tokio::spawn(async move {
            let expiry = async {
                if let (Some(signal), Some(ms)) = (finishing, self.options.finish_timeout_ms) {
                    signal.notified().await;
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                } else {
                    std::future::pending().await
                }
            };
            let error = {
                tokio::pin!(driver);
                tokio::select! {
                    biased;
                    _ = tx.closed() => { aborted.store(true, Ordering::Relaxed); return; },
                    _ = self.cancellation.cancelled() => {aborted.store(true, Ordering::Relaxed); ProtocolError::new(ErrorCode::Cancelled, "ASR session cancelled")},
                    _ = expiry => ProtocolError::new(ErrorCode::Timeout, "ASR finish timed out"),
                    () = &mut driver => { self.trace.finish(&tx).await; return; },
                }
            };
            // The driver and socket have already been dropped, even if the event queue is full.
            self.trace.finish(&tx).await;
            let _ = tx
                .send(StreamEvent::Error {
                    error: error.with_provider(self.provider).with_model(self.model),
                    fatal: true,
                })
                .await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchest_protocol::{AudioFormat, EventStream};
    use serde_json::{json, Value};
    use tokio::sync::oneshot;

    fn request(options: Value) -> StreamingTranscribeRequest {
        StreamingTranscribeRequest {
            language: None,
            format: AudioFormat::Pcm16Le,
            options: json!({"orchest_stream":options, "future_key":-10}),
        }
    }

    async fn blocked(
        options: Value,
        ready: bool,
    ) -> (Result<RealtimeHandle, ProtocolError>, oneshot::Receiver<()>) {
        let (guard, dropped) = oneshot::channel::<()>();
        let result = open(
            request(options),
            "test",
            "model",
            |req, control| async move {
                assert_eq!(req.options, json!({"future_key":-10}));
                let (input, mut rx) = mpsc::channel(1);
                let (tx, events) = EventStream::channel(1);
                let (meter, events) = VoiceMeter::attach(events, "test", "model", None, None);
                control.spawn(tx, meter, |out, meter| async move {
                    let _meter = meter;
                    let _guard = guard;
                    out.send(StreamEvent::Text {
                        delta: String::new(),
                    })
                    .await
                    .unwrap();
                    while rx.recv().await.is_some() {}
                    out.finishing();
                    std::future::pending::<()>().await;
                });
                if !ready {
                    std::future::pending::<()>().await;
                }
                Ok(RealtimeHandle { input, events })
            },
        )
        .await;
        (result, dropped)
    }

    #[tokio::test(start_paused = true)]
    async fn startup_timeout_releases_unacknowledged_driver() {
        let (result, dropped) = blocked(json!({"startup_timeout_ms":25}), false).await;
        assert_eq!(result.unwrap_err().code, ErrorCode::Timeout);
        assert!(dropped.await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn finish_timeout_starts_only_after_input_and_drops_before_error_delivery() {
        let (handle, mut dropped) = blocked(json!({"finish_timeout_ms":20}), true).await;
        let RealtimeHandle { input, mut events } = handle.unwrap();
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert!(matches!(
            dropped.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        drop(input);
        assert!(dropped.await.is_err());
        assert!(matches!(
            events.next().await,
            Some(StreamEvent::Text { .. })
        ));
        assert!(
            matches!(events.next().await,Some(StreamEvent::Error{error,fatal:true}) if error.code==ErrorCode::Timeout)
        );
        assert!(events.next().await.is_none());
    }

    #[tokio::test]
    async fn cancellation_and_receiver_drop_interrupt_an_idle_driver() {
        for cancel in [false, true] {
            let (handle, dropped) = blocked(json!({}), true).await;
            let RealtimeHandle { input, mut events } = handle.unwrap();
            assert!(events.next().await.is_some());
            if cancel {
                let signal = events.cancellation_handle().unwrap();
                signal.cancel();
                signal.cancel();
                assert!(
                    matches!(events.next().await,Some(StreamEvent::Error{error,fatal:true}) if error.code==ErrorCode::Cancelled)
                );
                assert!(events.next().await.is_none());
                assert_eq!(
                    events.take_voice_usage().await.unwrap().outcome,
                    orchest_protocol::VoiceOutcome::Cancelled
                );
            } else {
                drop(events);
            }
            assert!(tokio::time::timeout(Duration::from_secs(1), dropped)
                .await
                .unwrap()
                .is_err());
            assert!(input.is_closed());
        }
    }
}
