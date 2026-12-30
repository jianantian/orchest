//! Volcengine JSON realtime transcription. The binary bigmodel dialect is separate.
use super::{finalize_error, finalize_unsupported, FINALIZE_TIMEOUT};
use crate::{
    metering::VoiceMeter,
    transport::{ByteDuplex, WsDuplex, WsFrame},
};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use orchest_protocol::{
    Asr, AsrCapability, AudioFormat, Capability, CapabilityDescriptor, CapabilityEventExt,
    ErrorCode, EventStream, Language, LifecycleEvent, Modality, ProtocolError, RealtimeHandle,
    SegmentRef, SessionInput, StreamEvent, StreamingTranscribeRequest, TranscribeRequest,
    TranscribeResult, TranscriptStability, TranscriptUpdateKind, VoiceQuantity, VoiceUsageSource,
};
use orchest_provider_core::{
    catalog::AsrCatalogExt,
    registry::ProviderConfig,
    ws::{tungstenite::client::IntoClientRequest, WsConnector},
};
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use tokio::{
    sync::mpsc,
    time::{timeout, Instant},
};

mod options;
#[cfg(test)]
mod tests;

pub(crate) const MODEL: &str = "seed-asr-realtime-2.0";
const PROVIDER: &str = "volcengine";
const URL: &str = "wss://openspeech.bytedance.com/api/v3/speech-to-text/realtime";
pub(crate) const CATALOG_EXT: AsrCatalogExt = AsrCatalogExt::direct(
    "volcengine_realtime_asr_ws",
    &[
        AsrCapability::ClientFinalize,
        AsrCapability::ServerEndpointing,
        AsrCapability::SpeechStarted,
        AsrCapability::Words,
        AsrCapability::Speaker,
    ],
);

fn invalid(msg: &str) -> ProtocolError {
    ProtocolError::new(ErrorCode::InvalidRequest, msg).with_provider(PROVIDER)
}
fn failed(msg: &str) -> ProtocolError {
    ProtocolError::new(ErrorCode::ProviderStreamError, msg).with_provider(PROVIDER)
}
fn expired() -> ProtocolError {
    ProtocolError::new(ErrorCode::Timeout, "Volcengine realtime ASR timed out")
        .with_provider(PROVIDER)
}

struct Realtime {
    url: String,
    key: String,
    connector: WsConnector,
}

#[allow(clippy::result_large_err)] // justified: shared protocol error
pub(crate) fn build(cfg: &ProviderConfig) -> Result<Box<dyn Asr>, ProtocolError> {
    let key = cfg
        .api_key
        .clone()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            ProtocolError::new(ErrorCode::MissingApiKey, "Volcengine ASR requires api_key")
        })?;
    let url = cfg.api_url.as_deref().unwrap_or(URL);
    if !url.starts_with("wss://") {
        return Err(invalid("Volcengine ASR requires wss://"));
    }
    Ok(Box::new(Realtime {
        url: url.into(),
        key,
        connector: WsConnector::from_options(&cfg.options)?,
    }))
}

#[async_trait]
impl Asr for Realtime {
    fn provider_name(&self) -> &str {
        PROVIDER
    }
    fn model_name(&self) -> &str {
        MODEL
    }
    fn descriptor(&self) -> CapabilityDescriptor {
        CapabilityDescriptor::new(PROVIDER, MODEL, Capability::Asr)
            .streaming(true)
            .duplex(true)
            .with_input_modalities([Modality::Audio])
            .with_output_modalities([Modality::Text])
            .with_ext(CATALOG_EXT.to_descriptor_ext())
    }
    fn supported_languages(&self) -> &[Language] {
        &[]
    }
    async fn transcribe(&self, _: TranscribeRequest) -> Result<TranscribeResult, ProtocolError> {
        Err(ProtocolError::new(
            ErrorCode::UnsupportedOperation,
            "use start_stream for realtime ASR",
        ))
    }
    async fn start_stream(
        &self,
        request: StreamingTranscribeRequest,
    ) -> Result<RealtimeHandle, ProtocolError> {
        super::control::open(
            request,
            self.provider_name(),
            self.model_name(),
            |req, control| self.open_stream(req, control),
        )
        .await
    }
}

impl Realtime {
    async fn open_stream(
        &self,
        request: StreamingTranscribeRequest,
        control: super::control::Control,
    ) -> Result<RealtimeHandle, ProtocolError> {
        let config = options::prepare(request)?;
        let mut ws = self
            .url
            .as_str()
            .into_client_request()
            .map_err(|_| invalid("invalid ASR endpoint"))?;
        let mut key =
            orchest_provider_core::ws::tungstenite::http::HeaderValue::from_str(&self.key)
                .map_err(|_| invalid("invalid X-Api-Key"))?;
        key.set_sensitive(true);
        ws.headers_mut().insert("X-Api-Key", key);
        let socket = timeout(FINALIZE_TIMEOUT, self.connector.connect(ws))
            .await
            .map_err(|_| expired())?
            .map_err(|err| failed(&format!("ASR connection failed: {err}")))?;
        control.trace.mark("connected_ms");
        timeout(
            FINALIZE_TIMEOUT,
            start(WsDuplex::new(socket), config, control),
        )
        .await
        .map_err(|_| expired())?
    }
}

async fn send(
    ws: &mut impl ByteDuplex,
    kind: &str,
    mut data: Value,
) -> Result<String, ProtocolError> {
    let id = uuid::Uuid::new_v4().to_string();
    data["event_id"] = json!(id);
    data["type"] = json!(kind);
    timeout(FINALIZE_TIMEOUT, ws.send(WsFrame::Text(data.to_string())))
        .await
        .map_err(|_| expired())??;
    Ok(id)
}

async fn read(ws: &mut impl ByteDuplex) -> Result<Value, ProtocolError> {
    let Some(WsFrame::Text(text)) = ws.recv().await else {
        return Err(failed("expected JSON before session.closed"));
    };
    let value: Value = serde_json::from_str(&text).map_err(|_| failed("invalid ASR JSON"))?;
    if !value["type"].is_string() {
        return Err(failed("missing ASR event type"));
    }
    if value["type"] == "session.failed" {
        return Err(upstream(&value));
    }
    Ok(value)
}

fn upstream(event: &Value) -> ProtocolError {
    let e = &event["error"];
    let detail = super::UpstreamError::new(
        e["code"].as_str().map(String::from),
        e["message"].as_str().unwrap_or("ASR request failed"),
    );
    let mut error = detail.into_error(PROVIDER);
    error.diagnostic_metadata =
        json!({"event_id":e["event_id"],"param":e["param"],"type":e["type"]});
    error
}

async fn start(
    mut ws: impl ByteDuplex + 'static,
    config: options::Config,
    control: super::control::Control,
) -> Result<RealtimeHandle, ProtocolError> {
    send(&mut ws, "session.create", config.payload).await?;
    let reply = read(&mut ws).await?;
    if reply["type"] == "error" {
        return Err(upstream(&reply));
    }
    let Some(id) = reply["session"]["id"]
        .as_str()
        .filter(|id| !id.is_empty() && reply["type"] == "session.created")
    else {
        return Err(failed("expected session.created with session.id"));
    };
    let (input, rx) = mpsc::channel(32);
    let (tx, events) = EventStream::channel(64);
    let (meter, events) = VoiceMeter::attach(events, PROVIDER, MODEL, config.pcm, None);
    for event in [
        LifecycleEvent::RouteSelected {
            provider: PROVIDER.into(),
            model: MODEL.into(),
            trace_id: None,
        },
        LifecycleEvent::SessionStarted {
            session_id: Some(id.into()),
        },
    ] {
        let _ = tx.send(StreamEvent::Lifecycle(event)).await;
    }
    control.trace.mark("ready_ms");
    control.spawn(tx, meter, |tx, mut meter| async move {
        let mut state = State {
            vad: config.vad,
            ..State::default()
        };
        let result = state.run(ws, rx, &tx, &mut meter).await;
        for pending in state.pending {
            if pending.deadline.is_some() {
                let error = result
                    .as_ref()
                    .err()
                    .cloned()
                    .unwrap_or_else(|| failed("session ended before finalize"));
                let _ = tx.send(finalize_error(error)).await;
            }
        }
        let last = match result {
            Ok(()) => {
                meter.complete();
                StreamEvent::Lifecycle(LifecycleEvent::SessionClosed)
            }
            Err(error) => StreamEvent::Error { error, fatal: true },
        };
        let _ = tx.send(last).await;
    });
    Ok(RealtimeHandle { input, events })
}

// Errors identify the client event. Successful commits only expose an ordered
// item id, and transcription of different items may finish out of order.
struct Commit {
    event: String,
    item: Option<String>,
    deadline: Option<Instant>,
}
#[derive(Default)]
struct State {
    vad: bool,
    pending: VecDeque<Commit>,
    completed: HashSet<String>,
}

async fn wait_until(deadline: Option<Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

impl State {
    #[allow(clippy::result_large_err)] // justified: shared protocol error
    fn expire(&mut self, closing: Option<Instant>) -> Result<Vec<StreamEvent>, ProtocolError> {
        let now = Instant::now();
        if closing.is_some_and(|at| at <= now) {
            return Err(expired());
        }
        // Keep expired slots until acknowledged so late replies cannot answer a later commit.
        let mut errors = vec![];
        for p in &mut self.pending {
            if p.deadline.is_some_and(|at| at <= now) {
                p.deadline = None;
                errors.push(finalize_error(expired()));
            }
        }
        Ok(errors)
    }

    async fn run(
        &mut self,
        mut ws: impl ByteDuplex,
        mut rx: mpsc::Receiver<SessionInput>,
        tx: &super::control::Output,
        meter: &mut VoiceMeter,
    ) -> Result<(), ProtocolError> {
        let mut closing = None;
        loop {
            let deadline = self
                .pending
                .iter()
                .filter_map(|p| p.deadline)
                .chain(closing)
                .min();
            let events = tokio::select! {
                _ = wait_until(deadline) => self.expire(closing)?,
                input = rx.recv(), if closing.is_none() => match input {
                    Some(SessionInput::Audio(bytes)) => {
                        let audio = STANDARD.encode(&bytes);
                        send(&mut ws, "input_audio_buffer.append", json!({"audio": audio})).await?;
                        tx.audio_sent();
                    meter.audio_sent(bytes.len());
                        continue;
                    }
                    Some(SessionInput::Finalize) if self.vad => vec![finalize_unsupported(PROVIDER)],
                    Some(SessionInput::Finalize) => {
                        let result = send(&mut ws, "input_audio_buffer.commit", json!({})).await;
                        // Also settle this request if the write itself fails.
                        self.pending.push_back(Commit {
                            event: result.as_ref().cloned().unwrap_or_default(),
                            item: None,
                            deadline: Some(Instant::now() + FINALIZE_TIMEOUT),
                        });
                        result?;
                        continue;
                    }
                    end @ (None | Some(SessionInput::Interrupt)) => {
                        tx.finishing();
                        if end.is_some() { meter.cancel(); }
                        send(&mut ws, "session.close", json!({})).await?;
                        tx.trace.mark("finish_sent_ms");
                        closing = Some(Instant::now() + FINALIZE_TIMEOUT);
                        continue;
                    }
                    _ => continue,
                },
                reply = read(&mut ws) => {
                    let event = reply?;
                    if let Some(value) = event["usage"]["audio_duration_ms"].as_u64() {
                        meter.reported_audio(Some(VoiceQuantity {
                            value, source: VoiceUsageSource::ProviderReported,
                        }));
                    }
                    if event["type"] == "session.closed" {
                        return closing.map(|_| ()).ok_or_else(|| failed("unexpected session.closed"));
                    }
                    self.map(event)?
                }
            };
            for event in events {
                let _ = tx.send(event).await;
            }
        }
    }

    #[allow(clippy::result_large_err)] // justified: shared protocol error
    fn map(&mut self, e: Value) -> Result<Vec<StreamEvent>, ProtocolError> {
        let item = || {
            e["item_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| failed("missing ASR item_id"))
        };
        match e["type"].as_str() {
            Some("error") => {
                let error = upstream(&e);
                if let Some(i) = self
                    .pending
                    .iter()
                    .position(|p| e["error"]["event_id"] == p.event)
                {
                    let active = self.pending.remove(i).is_some_and(|p| p.deadline.is_some());
                    return Ok(active.then(|| finalize_error(error)).into_iter().collect());
                }
                Ok(vec![StreamEvent::Error {
                    error,
                    fatal: false,
                }])
            }
            Some("input_audio_buffer.committed") => {
                let id = item()?;
                if !self.completed.contains(id)
                    && !self.pending.iter().any(|p| p.item.as_deref() == Some(id))
                {
                    if let Some(p) = self.pending.iter_mut().find(|p| p.item.is_none()) {
                        p.item = Some(id.into())
                    }
                }
                Ok(vec![])
            }
            Some("input_audio_buffer.speech_started" | "input_audio_buffer.speech_stopped") => {
                let mut data = e.clone();
                data["segment_id"] = json!(item()?);
                Ok(vec![StreamEvent::Extension(CapabilityEventExt::Asr(data))])
            }
            Some(
                "conversation.item.input_audio_transcription.partial"
                | "conversation.item.input_audio_transcription.completed",
            ) => {
                let id = item()?;
                if self.completed.contains(id) {
                    return Ok(vec![]);
                }
                let done = e["type"] == "conversation.item.input_audio_transcription.completed";
                let text = e[if done {
                    "transcript"
                } else {
                    "partial_transcript"
                }]
                .as_str()
                .ok_or_else(|| failed("missing ASR transcript"))?;
                let segment = Some(SegmentRef {
                    segment_id: Some(id.into()),
                    update_kind: TranscriptUpdateKind::Snapshot,
                });
                let mut out = vec![];
                if !e["words"].is_null() || !e["extension"].is_null() {
                    out.push(StreamEvent::Extension(CapabilityEventExt::Asr(json!({
                        "segment_id": id,
                        "type": e["type"],
                        "words": e["words"],
                        "extension": e["extension"]
                    }))));
                }
                if !text.is_empty() {
                    out.push(StreamEvent::Transcript {
                        text: text.into(),
                        stability: if done {
                            TranscriptStability::Committed
                        } else {
                            TranscriptStability::Provisional
                        },
                        segment: segment.clone(),
                    });
                }
                if done {
                    self.completed.insert(id.into());
                    self.pending.retain(|p| p.item.as_deref() != Some(id));
                    out.push(StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech {
                        segment: if text.is_empty() { None } else { segment },
                    }));
                }
                Ok(out)
            }
            _ => Ok(vec![]),
        }
    }
}
