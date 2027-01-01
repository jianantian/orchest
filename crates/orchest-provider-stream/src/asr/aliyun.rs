//! Aliyun DashScope streaming-ASR (Fun-ASR / Qwen-Audio) on the spine (Issue 006).
//! Ported from `agent-runtime-asr-providers`'s `providers/aliyun`, over the spine
//! [`ProtocolError`] / [`StreamEvent`].
//!
//! DashScope frames control as **text** JSON (`run-task` → `result-generated*` →
//! `finish-task` → `task-finished`) and audio as **binary**. Each
//! `result-generated` carries a `sentence` whose `sentence_end` flags whether it
//! is committed.

use crate::metering::VoiceMeter;
use async_trait::async_trait;
use orchest_protocol::AsrCapability;
use orchest_protocol::{
    Asr, AudioFormat, Capability, CapabilityDescriptor, ErrorCode, EventStream, Language,
    LifecycleEvent, Modality, ProtocolError, RealtimeHandle, SegmentRef, SessionInput, StreamEvent,
    StreamingTranscribeRequest, TranscribeRequest, TranscribeResult, TranscriptStability,
    TranscriptUpdateKind,
};
use orchest_provider_core::aliyun_asr::{self, parse_context, ContextRole};
use orchest_provider_core::catalog::AsrCatalogExt;
use orchest_provider_core::registry::ProviderConfig;
use orchest_provider_core::ws::{tungstenite, WsConnector};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::sync::oneshot;

use crate::transport::{ByteDuplex, WsDuplex, WsFrame};

pub(crate) const QWEN_STREAM_PRICE: orchest_provider_core::voice::VoicePrice =
    orchest_provider_core::voice::VoicePrice {
        currency: "USD",
        unit: orchest_protocol::VoiceRateUnit::AudioSecond,
        price_per_unit: 0.000047,
        scope: "Qwen Audio 3.0 ASR Flash Streaming, Beijing",
        source_url: "https://www.alibabacloud.com/help/en/model-studio/model-pricing",
    };

const DEFAULT_WS_URL: &str = "wss://dashscope.aliyuncs.com/api-ws/v1/inference/";
pub(crate) const DEFAULT_MODEL: &str = aliyun_asr::STREAMING;

/// Whether this dialect honours `SessionInput::Finalize`. The DashScope
/// realtime ASR protocol only has `run-task` / `continue-task` /
/// `finish-task`, and `finish-task` ends the task, so there is no way to
/// finalize mid-session. See `docs/external/aliyun/asr/realtime/client-event.md`
/// and <https://help.aliyun.com/zh/model-studio/fun-asr-realtime-websocket-api>.
pub const CLIENT_FINALIZE: bool = false;

pub(crate) const CATALOG_EXT: AsrCatalogExt = AsrCatalogExt::direct(
    "dashscope_inference_ws",
    &[
        AsrCapability::ServerEndpointing,
        AsrCapability::SegmentTiming,
    ],
);

pub(crate) fn catalog_ext(model: &str) -> AsrCatalogExt {
    match model {
        aliyun_asr::STREAMING | aliyun_asr::MESSAGE => {
            AsrCatalogExt::direct(CATALOG_EXT.protocol, aliyun_asr::capabilities(model))
        }
        _ => CATALOG_EXT,
    }
}

#[derive(Serialize)]
struct ClientMessage {
    header: ClientHeader,
    payload: Value,
}

#[derive(Serialize)]
struct ClientHeader {
    action: String,
    task_id: String,
    streaming: String,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct ServerEvent {
    pub header: ServerHeader,
    #[serde(skip)]
    failure_body: Option<Value>,
    #[serde(default)]
    pub payload: Option<ServerPayload>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct ServerHeader {
    pub event: String,
    #[serde(default)]
    pub error_code: Option<String>,
    #[serde(default)]
    pub error_message: Option<String>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct ServerPayload {
    #[serde(default)]
    pub output: Option<Output>,
    #[serde(default)]
    pub usage: Option<ServerUsage>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct ServerUsage {
    pub duration: Option<f64>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct Output {
    #[serde(default)]
    pub sentence: Option<Sentence>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct Sentence {
    /// One-based on recognition results. Heartbeats reserve zero.
    #[serde(default)]
    pub sentence_id: Option<u64>,
    #[serde(default)]
    pub heartbeat: bool,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub sentence_end: bool,
    /// Optional offset in milliseconds. Alignment may change during decoding.
    #[serde(default)]
    pub begin_time: Option<i64>,
    #[serde(default)]
    pub end_time: Option<i64>,
}

/// Build the `run-task` text frame opening a recognition session.
#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (matches the workspace error convention)
pub fn build_run_task(
    task_id: &str,
    model: &str,
    options: &Value,
) -> Result<String, ProtocolError> {
    let context = parse_context(options)?;
    let mut parameters = match options {
        Value::Null => serde_json::Map::new(),
        Value::Object(object) => object.clone(),
        _ => {
            return Err(ProtocolError::new(
                ErrorCode::InvalidRequest,
                "Aliyun realtime ASR options must be an object",
            ))
        }
    };
    parameters.remove("context");
    parameters.entry("sample_rate").or_insert(json!(16000));
    parameters.entry("format").or_insert(json!("pcm"));
    if let Some(Value::String(rate)) = parameters.get("sample_rate") {
        if let Ok(hz) = rate.parse::<u64>() {
            parameters.insert("sample_rate".into(), json!(hz));
        }
    }
    let context = context
        .into_iter()
        .map(|message| match message.role {
            ContextRole::User => json!({
                "role": "user",
                "content": [{"type": "input_text", "text": message.text}]
            }),
            ContextRole::Assistant => json!({
                "role": "assistant",
                "content": [{"type": "text", "text": message.text}]
            }),
        })
        .collect::<Vec<_>>();
    let input = if context.is_empty() {
        json!({})
    } else {
        json!({"context": context})
    };
    let msg = ClientMessage {
        header: ClientHeader {
            action: "run-task".into(),
            task_id: task_id.into(),
            streaming: "duplex".into(),
        },
        payload: json!({
            "task_group": "audio",
            "task": "asr",
            "function": "recognition",
            "model": model,
            "parameters": Value::Object(parameters),
            "input": input,
        }),
    };
    serde_json::to_string(&msg)
        .map_err(|e| ProtocolError::new(ErrorCode::InvalidRequest, format!("serialize: {e}")))
}

/// Build the `finish-task` text frame closing the session.
#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (matches the workspace error convention)
pub fn build_finish_task(task_id: &str) -> Result<String, ProtocolError> {
    let msg = ClientMessage {
        header: ClientHeader {
            action: "finish-task".into(),
            task_id: task_id.into(),
            streaming: "duplex".into(),
        },
        payload: json!({ "input": {} }),
    };
    serde_json::to_string(&msg)
        .map_err(|e| ProtocolError::new(ErrorCode::InvalidRequest, format!("serialize: {e}")))
}

/// Parse a DashScope server event text frame.
#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (matches the workspace error convention)
pub fn parse_server_event(text: &str) -> Result<ServerEvent, ProtocolError> {
    // Only retain the original frame on failure. Error payloads need not
    // follow the recognition schema, even when the header is well formed.
    let parsed = serde_json::from_str::<ServerEvent>(text);
    if matches!(&parsed, Ok(event) if event.header.event != "task-failed") {
        return parsed.map_err(parse_error);
    }
    let body: Value = serde_json::from_str(text).map_err(parse_error)?;
    if body.pointer("/header/event").and_then(Value::as_str) == Some("task-failed") {
        return Ok(ServerEvent {
            header: ServerHeader {
                event: "task-failed".into(),
                error_code: body
                    .pointer("/header/error_code")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                error_message: body
                    .pointer("/header/error_message")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            },
            payload: None,
            failure_body: Some(body),
        });
    }
    parsed.map_err(parse_error)
}

fn parse_error(error: serde_json::Error) -> ProtocolError {
    ProtocolError::new(
        ErrorCode::ProviderStreamError,
        format!("failed to parse DashScope event: {error}"),
    )
}

impl ServerEvent {
    fn task_error(self) -> ProtocolError {
        aliyun_asr::upstream_error(
            ErrorCode::ProviderTaskFailed,
            self.failure_body.unwrap_or_else(|| {
                json!({"header": {
                    "error_message": self.header.error_message, "error_code": self.header.error_code
                }})
            }),
            "Aliyun task failed",
        )
    }
}

/// Stateful projector of DashScope events onto unified events:
/// `result-generated` → `Transcript` (`Committed` once `sentence_end`, else
/// `Provisional`); a committed sentence is a whole-sentence Stable, so the
/// mapper synthesizes the Turn (`EndOfSpeech` on the same segment) right after
/// it (ADR-0006 D6); `task-finished` → `SessionClosed`; `task-failed` → a
/// fatal `Error`.
///
/// Ignore heartbeats. Pin the first snapshot's native sentence number or local
/// fallback until commit, even if later frames omit the number or revise timing.
#[derive(Debug, Default)]
pub struct AliyunMapper {
    current_id: Option<u64>,
    current_native: Option<u64>,
    retired_native: u64,
    next_id: u64,
}

impl AliyunMapper {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn map(&mut self, event: ServerEvent) -> Vec<StreamEvent> {
        self.map_with_timing(event, false)
    }

    fn map_with_timing(&mut self, event: ServerEvent, timing: bool) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        match event.header.event.as_str() {
            "result-generated" => {
                if let Some(sentence) = event
                    .payload
                    .and_then(|p| p.output)
                    .and_then(|o| o.sentence)
                {
                    self.sentence(sentence, timing, &mut events);
                }
            }
            "task-finished" => {
                self.discard(&mut events);
                events.push(StreamEvent::Lifecycle(LifecycleEvent::SessionClosed));
            }
            "task-failed" => events.push(StreamEvent::Error {
                error: event.task_error(),
                fatal: true,
            }),
            _ => {}
        }
        events
    }

    fn segment(id: u64) -> SegmentRef {
        SegmentRef {
            segment_id: Some(format!("s{id}")),
            update_kind: TranscriptUpdateKind::Snapshot,
        }
    }

    fn retire(&mut self) {
        if let Some(id) = self.current_id.take() {
            self.next_id = id.saturating_add(1);
        }
        if let Some(native) = self.current_native.take() {
            self.retired_native = native;
        }
    }

    fn discard(&mut self, events: &mut Vec<StreamEvent>) {
        if let Some(id) = self.current_id {
            // Clear the preview without inventing a Stable or a Turn.
            events.push(StreamEvent::Transcript {
                segment: Some(Self::segment(id)),
                text: String::new(),
                stability: TranscriptStability::Provisional,
            });
        }
        self.retire();
    }

    fn sentence(&mut self, s: Sentence, timing: bool, events: &mut Vec<StreamEvent>) {
        if s.heartbeat || (s.text.is_empty() && !s.sentence_end) {
            return;
        }
        // DashScope numbers sentences monotonically from one. Keep this
        // watermark separate from synthetic IDs, including when the first
        // numbered frame arrives after an unnumbered draft.
        if let Some(native) = s.sentence_id.filter(|n| *n > 0) {
            if native <= self.retired_native || self.current_native.is_some_and(|n| native < n) {
                return;
            }
            if self.current_native.is_some_and(|n| native > n) {
                self.discard(events);
            }
            self.current_native = Some(native);
        }
        if s.text.is_empty() {
            self.discard(events);
            return;
        }
        let id = *self
            .current_id
            .get_or_insert(self.current_native.unwrap_or_default().max(self.next_id));
        let segment = Some(Self::segment(id));
        if timing {
            events.extend(super::timing_event(&segment, s.begin_time, s.end_time));
        }
        events.push(StreamEvent::Transcript {
            text: s.text,
            stability: if s.sentence_end {
                TranscriptStability::Committed
            } else {
                TranscriptStability::Provisional
            },
            segment: segment.clone(),
        });
        if s.sentence_end {
            self.retire();
            events.push(StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech {
                segment,
            }));
        }
    }
}

/// Drive one DashScope session: send `run_task` (text), client audio as
/// **binary**, `finish_task` (text) on input end; inbound **text** events project
/// via [`AliyunMapper`]. Ends on `task-finished` / `task-failed` / transport EOF.
#[allow(clippy::too_many_arguments)] // justified: driver channels and wire commands have distinct ownership
pub async fn run_aliyun_stream<T: ByteDuplex>(
    mut transport: T,
    run_task: String,
    finish_task: String,
    mut input: mpsc::Receiver<SessionInput>,
    events: impl Into<super::control::Output>,
    ready: oneshot::Sender<Result<(), ProtocolError>>,
    mut meter: VoiceMeter,
) {
    let events = events.into();
    if transport.send(WsFrame::Text(run_task)).await.is_err() {
        let _ = ready.send(Err(ProtocolError::new(
            ErrorCode::ProviderStreamError,
            "failed to send Aliyun run-task",
        )));
        return;
    }
    let mut mapper = AliyunMapper::new();
    loop {
        let Some(frame) = transport.recv().await else {
            let _ = ready.send(Err(ProtocolError::new(
                ErrorCode::ProviderStreamError,
                "Aliyun stream closed before task-started",
            )));
            return;
        };
        let Some(text) = frame.as_text() else {
            continue;
        };
        let event = match parse_server_event(text) {
            Ok(event) => event,
            Err(error) => {
                let _ = ready.send(Err(error));
                return;
            }
        };
        match event.header.event.as_str() {
            "task-started" => {
                events.trace.mark("ready_ms");
                let _ = ready.send(Ok(()));
                break;
            }
            "task-failed" => {
                let mut error = event.task_error();
                error.model = meter.model().map(str::to_owned);
                let _ = ready.send(Err(error));
                return;
            }
            other => {
                let _ = ready.send(Err(ProtocolError::new(
                    ErrorCode::ProviderStreamError,
                    format!("unexpected Aliyun event before task-started: {other}"),
                )));
                return;
            }
        }
    }
    let mut input_open = true;
    loop {
        tokio::select! {
            maybe_input = input.recv(), if input_open => match maybe_input {
                Some(SessionInput::Audio(bytes)) => {
                    if transport.send(WsFrame::Binary(bytes.to_vec())).await.is_err() {
                        let _ = events.send(StreamEvent::Error {
                            error: ProtocolError::new(
                                ErrorCode::ProviderStreamError,
                                "failed to send Aliyun audio frame",
                            ),
                            fatal: true,
                        }).await;
                        break;
                    }
                    events.audio_sent();
                    meter.audio_sent(bytes.len());
                }
                end @ (None | Some(SessionInput::Interrupt)) => {
                    if end.is_some() {
                        meter.cancel();
                    }
                    input_open = false;
                    events.finishing();
                    if transport.send(WsFrame::Text(finish_task.clone())).await.is_err() {
                        let _ = events.send(StreamEvent::Error {
                            error: ProtocolError::new(
                                ErrorCode::ProviderStreamError,
                                "failed to send Aliyun finish-task",
                            ),
                            fatal: true,
                        }).await;
                        break;
                    }
                    events.trace.mark("finish_sent_ms");
                }
                Some(SessionInput::Finalize) => {
                    if events.send(super::finalize_unsupported("aliyun")).await.is_err() {
                        return;
                    }
                }
                Some(_) => {}
            },
            maybe_frame = transport.recv() => match maybe_frame.as_ref().and_then(WsFrame::as_text) {
                Some(text) => match parse_server_event(text) {
                    Ok(event) => {
                        if let Some(seconds) = event.payload.as_ref().and_then(|payload| payload.usage.as_ref()).and_then(|usage| usage.duration) {
                            let source = match meter.model() {
                                Some("qwen-audio-3.0-asr-flash-streaming" | "fun-asr-realtime") =>
                                    orchest_protocol::VoiceUsageSource::ProviderBilled,
                                _ => orchest_protocol::VoiceUsageSource::ProviderReported,
                            };
                            meter.reported_audio(orchest_provider_core::voice::duration_from_seconds(
                                seconds, source,
                            ));
                        }
                        if event.header.event == "task-finished" {
                            meter.complete();
                        }
                        let terminal = matches!(
                            event.header.event.as_str(),
                            "task-finished" | "task-failed"
                        );
                        for mut unified in mapper.map_with_timing(event, events.timing) {
                            if let StreamEvent::Error { error, .. } = &mut unified {
                                error.model = meter.model().map(str::to_owned);
                            }
                            if events.send(unified).await.is_err() {
                                return;
                            }
                        }
                        if terminal {
                            break;
                        }
                    }
                    Err(error) => {
                        let _ = events.send(StreamEvent::Error { error, fatal: true }).await;
                        break;
                    }
                },
                None => match maybe_frame {
                    Some(_) => continue,
                    None => {
                        let _ = events.send(StreamEvent::Error {
                            error: ProtocolError::new(
                                ErrorCode::ProviderStreamError,
                                "Aliyun stream closed before a terminal event",
                            ),
                            fatal: true,
                        }).await;
                        break;
                    },
                },
            },
        }
    }
}

/// Aliyun streaming-ASR configuration.
#[derive(Debug, Clone)]
pub struct AliyunAsrConfig {
    pub model: String,
    pub ws_url: String,
    pub api_key: String,
}

/// The aliyun DashScope streaming ASR provider as the spine [`Asr`].
pub struct AliyunAsr {
    config: AliyunAsrConfig,
}

impl AliyunAsr {
    pub fn new(config: AliyunAsrConfig) -> Self {
        Self { config }
    }
}

#[allow(clippy::result_large_err)] // justified: ProtocolError carries provider diagnostics by workspace convention
fn realtime_format_name(format: AudioFormat) -> Result<&'static str, ProtocolError> {
    match format {
        AudioFormat::Pcm | AudioFormat::Pcm16Le => Ok("pcm"),
        AudioFormat::Wav | AudioFormat::WavPcm16Le => Ok("wav"),
        AudioFormat::Mp3 => Ok("mp3"),
        AudioFormat::Opus | AudioFormat::OggOpus => Ok("opus"),
        AudioFormat::Aac => Ok("aac"),
        _ => Err(ProtocolError::new(
            ErrorCode::UnsupportedAudioFormat,
            "audio format is not supported by Aliyun realtime ASR",
        )),
    }
}

fn connection_error(error: tungstenite::Error) -> ProtocolError {
    match error {
        tungstenite::Error::Http(response) => aliyun_asr::http_error(
            response.status().as_u16(),
            response.body().as_deref().unwrap_or_default(),
        ),
        other => ProtocolError::new(
            ErrorCode::ProviderStreamError,
            format!("Aliyun WebSocket connection failed: {other}"),
        )
        .with_provider("aliyun"),
    }
}

fn host_of(url: &str) -> &str {
    url.strip_prefix("wss://")
        .or_else(|| url.strip_prefix("ws://"))
        .and_then(|s| s.split(['/', '?']).next())
        .unwrap_or("dashscope.aliyuncs.com")
}

/// The static descriptor the registry filters on for the aliyun dialect.
pub fn entry_descriptor() -> CapabilityDescriptor {
    CapabilityDescriptor::new("aliyun", DEFAULT_MODEL, Capability::Asr)
        .streaming(true)
        .duplex(true)
        .with_input_modalities([Modality::Audio])
        .with_output_modalities([Modality::Text])
        .with_ext(catalog_ext(DEFAULT_MODEL).to_descriptor_ext())
}

/// Build an [`AliyunAsr`] from a registry [`ProviderConfig`].
#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (matches the workspace error convention)
pub fn from_provider_config(cfg: &ProviderConfig) -> Result<AliyunAsr, ProtocolError> {
    let api_key = cfg
        .api_key
        .clone()
        .ok_or_else(|| ProtocolError::new(ErrorCode::MissingApiKey, "aliyun requires api_key"))?;
    let model = if cfg.model.is_empty() {
        DEFAULT_MODEL.to_string()
    } else {
        cfg.model.clone()
    };
    let ws_url = cfg
        .api_url
        .clone()
        .unwrap_or_else(|| DEFAULT_WS_URL.to_string());
    Ok(AliyunAsr::new(AliyunAsrConfig {
        model,
        ws_url,
        api_key,
    }))
}

#[async_trait]
impl Asr for AliyunAsr {
    fn provider_name(&self) -> &str {
        "aliyun"
    }

    fn model_name(&self) -> &str {
        &self.config.model
    }

    fn descriptor(&self) -> CapabilityDescriptor {
        CapabilityDescriptor::new("aliyun", self.config.model.clone(), Capability::Asr)
            .streaming(true)
            .duplex(true)
            .with_input_modalities([Modality::Audio])
            .with_output_modalities([Modality::Text])
            .with_ext(catalog_ext(&self.config.model).to_descriptor_ext())
    }

    fn supported_languages(&self) -> &[Language] {
        &[]
    }

    async fn transcribe(
        &self,
        _request: TranscribeRequest,
    ) -> Result<TranscribeResult, ProtocolError> {
        Err(ProtocolError::new(
            ErrorCode::UnsupportedOperation,
            "aliyun ASR is streaming-only; use start_stream",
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

impl AliyunAsr {
    async fn open_stream(
        &self,
        mut request: StreamingTranscribeRequest,
        control: super::control::Control,
    ) -> Result<RealtimeHandle, ProtocolError> {
        catalog_ext(&self.config.model).take_required_capabilities(&mut request.options)?;
        if !self.config.ws_url.starts_with("wss://") {
            return Err(ProtocolError::new(
                ErrorCode::InvalidRequest,
                "WebSocket URL must use wss:// for secure credential transport",
            ));
        }
        let task_id = uuid::Uuid::new_v4().simple().to_string();
        let connector = WsConnector::from_options(&request.options)?;
        let mut options = match request.options {
            Value::Null => serde_json::Map::new(),
            Value::Object(object) => object,
            _ => {
                return Err(ProtocolError::new(
                    ErrorCode::InvalidRequest,
                    "Aliyun realtime ASR options must be an object",
                ))
            }
        };
        options.remove("ca_cert_pem");
        options.insert(
            "format".into(),
            json!(realtime_format_name(request.format)?),
        );
        if let Some(language) = request.language {
            aliyun_asr::set_language(&mut options, &language.0);
        }
        let sample_rate = options.get("sample_rate").map_or(Some(16_000), |value| {
            value.as_u64().or_else(|| value.as_str()?.parse().ok())
        });
        let run_task = build_run_task(&task_id, &self.config.model, &Value::Object(options))?;
        let finish_task = build_finish_task(&task_id)?;

        let ws_request = tungstenite::http::Request::builder()
            .uri(&self.config.ws_url)
            .header("Authorization", format!("bearer {}", self.config.api_key))
            .header("Host", host_of(&self.config.ws_url))
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header(
                "Sec-WebSocket-Key",
                tungstenite::handshake::client::generate_key(),
            )
            .body(())
            .map_err(|e| {
                ProtocolError::new(ErrorCode::InvalidRequest, format!("build ws request: {e}"))
            })?;

        let ws_stream = connector
            .connect(ws_request)
            .await
            .map_err(|error| connection_error(error).with_model(self.config.model.clone()))?;
        control.trace.mark("connected_ms");

        let (input_tx, input_rx) = mpsc::channel(32);
        let (events_tx, events) = EventStream::channel(64);
        let (meter, events) = VoiceMeter::attach(
            events,
            "aliyun",
            &self.config.model,
            sample_rate.and_then(|rate| crate::metering::pcm16(request.format, rate, 1)),
            (self.config.model == "qwen-audio-3.0-asr-flash-streaming"
                && self.config.ws_url == DEFAULT_WS_URL)
                .then_some(QWEN_STREAM_PRICE),
        );
        let (ready_tx, ready_rx) = oneshot::channel();
        control.spawn(events_tx, meter, |events_tx, meter| {
            run_aliyun_stream(
                crate::fixture::live(WsDuplex::new(ws_stream)),
                run_task,
                finish_task,
                input_rx,
                events_tx,
                ready_tx,
                meter,
            )
        });
        ready_rx.await.map_err(|_| {
            ProtocolError::new(
                ErrorCode::ProviderStreamError,
                "Aliyun stream startup task closed before readiness",
            )
        })??;
        Ok(RealtimeHandle {
            input: input_tx,
            events,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn event(name: &str, text: Option<&str>, sentence_end: bool) -> String {
        event_at(name, text, sentence_end, None)
    }

    fn event_at(
        name: &str,
        text: Option<&str>,
        sentence_end: bool,
        begin_time: Option<i64>,
    ) -> String {
        let payload = text.map(|t| {
            json!({"output": {"sentence": {"text": t, "sentence_end": sentence_end, "begin_time": begin_time}}})
        });
        json!({"header": {"event": name}, "payload": payload}).to_string()
    }

    #[test]
    fn run_task_and_finish_task_shapes() {
        let run = build_run_task(
            "t1",
            DEFAULT_MODEL,
            &json!({
                "sample_rate": 48000,
                "language_hints": ["zh", "en"],
                "vocabulary": {"Murmur": 50},
                "vad_model": "near_meeting_16k",
                "max_sentence_silence": 1500,
                "speech_noise_threshold": 0.1,
                "context": [
                    {"role": "user", "text": "Murmur"},
                    {"role": "assistant", "text": "好的"}
                ]
            }),
        )
        .unwrap();
        assert!(run.contains("run-task") && run.contains(DEFAULT_MODEL));
        let value: Value = serde_json::from_str(&run).unwrap();
        assert_eq!(value["payload"]["parameters"]["sample_rate"], 48000);
        let parameters = &value["payload"]["parameters"];
        assert_eq!(parameters["language_hints"], json!(["zh", "en"]));
        assert_eq!(parameters["vocabulary"]["Murmur"], 50);
        assert_eq!(parameters["vad_model"], "near_meeting_16k");
        assert_eq!(parameters["max_sentence_silence"], 1500);
        assert_eq!(parameters["speech_noise_threshold"], 0.1);
        assert!(value["payload"]["parameters"].get("context").is_none());
        assert_eq!(value["payload"]["input"]["context"][0]["role"], "user");
        assert_eq!(
            value["payload"]["input"]["context"][0]["content"][0]["type"],
            "input_text"
        );
        assert!(build_finish_task("t1").unwrap().contains("finish-task"));
    }

    #[test]
    fn forwards_vendor_options_independently_of_the_catalog() {
        let options = json!({
            "sample_rate": 48000, "format":"pcm", "language_hints":["zh","en","ko","ja","fr"],
            "vocabulary":{"x":99}, "max_sentence_silence":8000, "speech_noise_threshold":1.5,
            "vad_model":"next", "semantic_punctuation_enabled":true,
            "intermediate_result_enabled":true, "disfluency_removal_enabled":true,
            "future_option":{"mode":"new"}
        });
        for model in [DEFAULT_MODEL, aliyun_asr::MESSAGE, "custom"] {
            let run = build_run_task("t", model, &options).unwrap();
            let value: Value = serde_json::from_str(&run).unwrap();
            assert_eq!(value["payload"]["parameters"], options);
        }
    }

    #[test]
    fn maps_result_generated_with_stability() {
        let mut mapper = AliyunMapper::new();
        let provisional =
            parse_server_event(&event("result-generated", Some("hi"), false)).unwrap();
        assert!(matches!(
            mapper.map(provisional).as_slice(),
            [StreamEvent::Transcript {
                stability: TranscriptStability::Provisional,
                ..
            }]
        ));
        let committed = parse_server_event(&event("result-generated", Some("hi"), true)).unwrap();
        assert!(matches!(
            mapper.map(committed).as_slice(),
            [
                StreamEvent::Transcript {
                    stability: TranscriptStability::Committed,
                    segment: Some(SegmentRef { segment_id: Some(stable), .. }),
                    ..
                },
                StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech {
                    segment: Some(SegmentRef { segment_id: Some(turn), .. }),
                }),
            ] if stable == turn
        ));
    }

    #[test]
    fn message_commits_once_with_or_without_intermediate_results() {
        let model = "qwen-audio-3.1-asr-flash-message";
        for preview in [false, true] {
            let options =
                json!({"intermediate_result_enabled": preview, "disfluency_removal_enabled": true});
            let run: Value =
                serde_json::from_str(&build_run_task("id", model, &options).unwrap()).unwrap();
            assert_eq!(run["payload"]["model"], model);
            assert_eq!(
                run["payload"]["parameters"]["intermediate_result_enabled"],
                preview
            );
            let mut mapper = AliyunMapper::new();
            if preview {
                let draft = parse_server_event(&event_at(
                    "result-generated",
                    Some("嗯明天"),
                    false,
                    Some(0),
                ))
                .unwrap();
                assert!(matches!(mapper.map(draft).as_slice(), [
                    StreamEvent::Transcript { segment: Some(s), stability: TranscriptStability::Provisional, .. }
                ] if s.segment_id.as_deref() == Some("s0")));
            }
            let final_frame = parse_server_event(&event_at(
                "result-generated",
                Some("明天。"),
                true,
                Some(120),
            ))
            .unwrap();
            assert!(matches!(mapper.map(final_frame).as_slice(), [
                StreamEvent::Transcript { segment: Some(s), text, stability: TranscriptStability::Committed },
                StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech { segment: Some(turn) })
            ] if s == turn && s.segment_id.as_deref() == Some("s0") && text == "明天。"));
        }
    }

    #[test]
    fn timing_follows_revisions_without_changing_identity() {
        let mut mapper = AliyunMapper::new();
        for (begin, end) in [(None, false), (Some(0), false), (Some(120), true)] {
            let frame = parse_server_event(&event_at("result-generated", Some("word"), end, begin))
                .unwrap();
            let events = mapper.map_with_timing(frame, true);
            if begin.is_some() {
                assert!(
                    matches!(&events[0],StreamEvent::Extension(orchest_protocol::CapabilityEventExt::Asr(data))
                    if data == &json!({"type":"segment_timing","segment_id":"s0","begin_ms":begin,"end_ms":null}))
                );
            }
            assert!(
                matches!(&events[usize::from(begin.is_some())],StreamEvent::Transcript {segment:Some(s),..}
                if s.segment_id.as_deref()==Some("s0"))
            );
        }
    }

    #[test]
    fn native_ids_survive_missing_fields_and_heartbeats() {
        let mut mapper = AliyunMapper::new();
        let mut check = |sentence: Value, expected: Option<&str>| {
            let wire = json!({"header": {"event": "result-generated"},
                "payload": {"output": {"sentence": sentence}}});
            let events = mapper.map(parse_server_event(&wire.to_string()).unwrap());
            match expected {
                None => assert!(events.is_empty()),
                Some(id) => assert!(matches!(&events[0], StreamEvent::Transcript {
                    segment: Some(segment), ..
                } if segment.segment_id.as_deref() == Some(id))),
            }
        };
        check(json!({"heartbeat": true, "sentence_id": 0}), None);
        check(
            json!({"text":"今天", "sentence_id":7, "begin_time":0}),
            Some("s7"),
        );
        check(
            json!({"heartbeat":true, "sentence_id":0, "text":"ping", "sentence_end":true}),
            None,
        );
        check(
            json!({"text":"今天下午", "begin_time":120, "sentence_end":true}),
            Some("s7"),
        );
        check(json!({"text":"周末"}), Some("s8"));
        check(
            json!({"text":"周末见", "sentence_id":9, "sentence_end":true}),
            Some("s8"),
        );
        check(json!({"text":"明天", "sentence_id":10}), Some("s10"));
    }

    #[test]
    fn snapshots_replace_drafts_despite_revised_or_missing_offsets() {
        let mut mapper = AliyunMapper::new();
        let mut segments = std::collections::BTreeMap::new();
        for (id, begin, text, end) in [
            ("s0", Some(0), "今天", false),
            ("s0", Some(80), "今天下", false),
            ("s0", Some(120), "今天下午3点", false),
            ("s0", Some(160), "今天下午3点记得去图书馆划书", false),
            ("s0", Some(120), "今天下午3点记得去图书馆还书。", true),
            ("s1", Some(120), "周末", false),
            ("s1", None, "周末约了", false),
            ("s1", Some(120), "周末约了林医生。", true),
        ] {
            let wire = event_at("result-generated", Some(text), end, begin);
            let events = mapper.map(parse_server_event(&wire).unwrap());
            let StreamEvent::Transcript {
                segment: Some(segment),
                text,
                stability,
            } = &events[0]
            else {
                panic!("missing snapshot")
            };
            assert_eq!(segment.update_kind, TranscriptUpdateKind::Snapshot);
            assert_eq!(segment.segment_id.as_deref(), Some(id));
            if end {
                assert_eq!(*stability, TranscriptStability::Committed);
                assert!(matches!(&events[1..], [StreamEvent::Lifecycle(
                    LifecycleEvent::EndOfSpeech { segment: Some(turn) }
                )] if turn == segment));
            } else {
                assert_eq!(*stability, TranscriptStability::Provisional);
                assert_eq!(events.len(), 1);
            }
            segments.insert(
                segment.segment_id.clone().unwrap(),
                (text.clone(), *stability),
            );
        }
        assert!(segments
            .values()
            .all(|(_, s)| *s == TranscriptStability::Committed));
        let transcript: String = segments.into_values().map(|(text, _)| text).collect();
        assert_eq!(transcript, "今天下午3点记得去图书馆还书。周末约了林医生。");
    }

    #[test]
    fn mapper_numbers_sentences_without_begin_time() {
        let mut mapper = AliyunMapper::new();
        let p1 = parse_server_event(&event("result-generated", Some("he"), false)).unwrap();
        let c1 = parse_server_event(&event("result-generated", Some("hello"), true)).unwrap();
        let p2 = parse_server_event(&event("result-generated", Some("wo"), false)).unwrap();
        let ids: Vec<String> = [p1, c1, p2]
            .into_iter()
            .map(|e| match mapper.map(e).into_iter().next() {
                Some(StreamEvent::Transcript {
                    segment:
                        Some(SegmentRef {
                            segment_id: Some(id),
                            ..
                        }),
                    ..
                }) => id,
                other => panic!("expected Transcript with segment, got {other:?}"),
            })
            .collect();
        // Provisional and its committed share the id; the next sentence bumps it.
        assert_eq!(ids, ["s0", "s0", "s1"]);
    }

    fn snapshot(
        mapper: &mut AliyunMapper,
        id: Option<u64>,
        text: &str,
        done: bool,
    ) -> Vec<StreamEvent> {
        let frame = json!({"header":{"event":"result-generated"},"payload":{"output":{
            "sentence":{"text":text,"sentence_id":id,"sentence_end":done}
        }}});
        mapper.map(parse_server_event(&frame.to_string()).unwrap())
    }

    fn is_draft(event: &StreamEvent, id: &str, expected: &str) -> bool {
        matches!(event,StreamEvent::Transcript{stability:TranscriptStability::Provisional,
            segment:Some(s),text} if s.segment_id.as_deref()==Some(id) && text==expected)
    }

    #[test]
    fn empty_final_and_close_withdraw_only_the_outstanding_draft() {
        let mut mapper = AliyunMapper::new();
        assert!(is_draft(
            &snapshot(&mut mapper, Some(1), "a", false)[0],
            "s1",
            "a"
        ));
        assert!(
            matches!(&snapshot(&mut mapper,None,"",true)[..],[clear] if is_draft(clear,"s1",""))
        );
        assert!(snapshot(&mut mapper, Some(1), "late", true).is_empty());
        assert!(is_draft(
            &snapshot(&mut mapper, None, "b", false)[0],
            "s2",
            "b"
        ));
        let close = parse_server_event(&event("task-finished", None, false)).unwrap();
        assert!(
            matches!(&mapper.map(close)[..],[clear,StreamEvent::Lifecycle(LifecycleEvent::SessionClosed)] if is_draft(clear,"s2",""))
        );
    }

    #[test]
    fn new_sentence_retires_old_draft_and_late_replays_cannot_steal_it() {
        let mut mapper = AliyunMapper::new();
        snapshot(&mut mapper, Some(7), "old", false);
        assert!(matches!(&snapshot(&mut mapper,Some(8),"new",false)[..],
            [a,b] if is_draft(a,"s7","") && is_draft(b,"s8","new")));
        assert!(snapshot(&mut mapper, Some(7), "old", true).is_empty());
        assert!(matches!(&snapshot(&mut mapper,None,"new",true)[..],
            [StreamEvent::Transcript{segment:Some(s),stability:TranscriptStability::Committed,..},
            StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech{..})] if s.segment_id.as_deref()==Some("s8")));
        assert!(snapshot(&mut mapper, Some(8), "new", true).is_empty());
        // Equal words in distinct sentences still count, even without native IDs.
        for id in [Some(9), None, None] {
            assert_eq!(snapshot(&mut mapper, id, "new", true).len(), 2);
        }
    }

    #[test]
    fn maps_finished_and_failed() {
        let mut mapper = AliyunMapper::new();
        let finished = parse_server_event(&event("task-finished", None, false)).unwrap();
        assert!(matches!(
            mapper.map(finished).as_slice(),
            [StreamEvent::Lifecycle(LifecycleEvent::SessionClosed)]
        ));
        let failed = parse_server_event(
            &json!({"header": {"event": "task-failed", "error_message": "boom"}}).to_string(),
        )
        .unwrap();
        assert!(matches!(
            mapper.map(failed).as_slice(),
            [StreamEvent::Error { fatal: true, .. }]
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn diagnostics_follow_actual_wire_writes_and_precede_close() {
        let (out, mut upstream) = mpsc::channel(8);
        let (reply, inbound) = mpsc::channel(8);
        let request = StreamingTranscribeRequest {
            format: orchest_protocol::AudioFormat::Pcm16Le,
            language: None,
            options: json!({"orchest_stream":{"diagnostics":true},"future_option":42}),
        };
        let task = tokio::spawn(crate::asr::control::open(
            request,
            "aliyun",
            "model",
            |req, control| async move {
                let (input, rx) = mpsc::channel(8);
                let (tx, events) = EventStream::channel(8);
                let (ready, started) = oneshot::channel();
                let run = build_run_task("t", "model", &req.options)?;
                control.trace.mark("connected_ms");
                control.spawn(tx, VoiceMeter::default(), |events, meter| {
                    run_aliyun_stream(
                        ChannelDuplex { out, inbound },
                        run,
                        String::from("finish"),
                        rx,
                        events,
                        ready,
                        meter,
                    )
                });
                started.await.unwrap()?;
                Ok(RealtimeHandle { input, events })
            },
        ));
        let WsFrame::Text(run) = upstream.recv().await.unwrap() else {
            panic!()
        };
        assert!(!run.contains("orchest_stream"));
        assert!(run.contains("future_option"));
        tokio::time::sleep(Duration::from_millis(5)).await;
        reply
            .send(WsFrame::Text(event("task-started", None, false)))
            .await
            .unwrap();
        let RealtimeHandle { input, mut events } = task.await.unwrap().unwrap();
        for _ in 0..2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            input
                .send(SessionInput::Audio(bytes::Bytes::from_static(b"private")))
                .await
                .unwrap();
            assert!(matches!(upstream.recv().await, Some(WsFrame::Binary(_))));
        }
        drop(input);
        assert!(matches!(upstream.recv().await, Some(WsFrame::Text(_))));
        tokio::time::sleep(Duration::from_millis(30)).await;
        reply
            .send(WsFrame::Text(event(
                "result-generated",
                Some("secret"),
                true,
            )))
            .await
            .unwrap();
        assert!(matches!(
            events.next().await,
            Some(StreamEvent::Transcript { .. })
        ));
        assert!(matches!(
            events.next().await,
            Some(StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech { .. }))
        ));
        tokio::time::sleep(Duration::from_millis(1)).await;
        reply
            .send(WsFrame::Text(event("task-finished", None, false)))
            .await
            .unwrap();
        let Some(StreamEvent::Extension(orchest_protocol::CapabilityEventExt::Asr(data))) =
            events.next().await
        else {
            panic!()
        };
        assert_eq!(
            data["elapsed_ms"],
            json!({"connected_ms":0,"ready_ms":5,"first_audio_ms":15,"last_audio_ms":25,
            "input_drained_ms":25,"finish_sent_ms":25,"first_text_ms":55,"last_commit_ms":55,"terminal_ms":56})
        );
        assert!(matches!(
            events.next().await,
            Some(StreamEvent::Lifecycle(LifecycleEvent::SessionClosed))
        ));
        assert!(events.next().await.is_none());
    }

    struct ChannelDuplex {
        out: mpsc::Sender<WsFrame>,
        inbound: mpsc::Receiver<WsFrame>,
    }

    #[async_trait]
    impl ByteDuplex for ChannelDuplex {
        async fn send(&mut self, frame: WsFrame) -> Result<(), ProtocolError> {
            self.out
                .send(frame)
                .await
                .map_err(|_| ProtocolError::new(ErrorCode::ProviderStreamError, "closed"))
        }
        async fn recv(&mut self) -> Option<WsFrame> {
            self.inbound.recv().await
        }
    }

    #[test]
    fn rejected_upgrade_retains_status_and_plain_text_body() {
        let response = tungstenite::http::Response::builder()
            .status(403)
            .body(Some(b"workspace denied".to_vec()))
            .unwrap();
        let error = connection_error(tungstenite::Error::Http(response));
        assert_eq!(error.status, Some(403));
        assert_eq!(error.message, "workspace denied");
        assert_eq!(
            error.upstream.unwrap().body.as_ref(),
            Some(&json!("workspace denied"))
        );
    }

    #[tokio::test]
    async fn task_failures_retain_the_entire_frame_before_and_after_ready() {
        let body = json!({"header":{"event":"task-failed","error_code":"BadWeight",
            "error_message":"热词权重无效","task_id":"id"},"payload":{"output":"extra detail"}});
        for started in [false, true] {
            let (out, _sent) = mpsc::channel(2);
            let (incoming, inbound) = mpsc::channel(2);
            let (_audio, input) = mpsc::channel(2);
            let (events, mut rx) = mpsc::channel(2);
            let (ready, result) = oneshot::channel();
            if started {
                incoming
                    .send(WsFrame::Text(event("task-started", None, false)))
                    .await
                    .unwrap();
            }
            incoming
                .send(WsFrame::Text(body.to_string()))
                .await
                .unwrap();
            run_aliyun_stream(
                ChannelDuplex { out, inbound },
                "run".into(),
                "finish".into(),
                input,
                events,
                ready,
                VoiceMeter::default(),
            )
            .await;
            let error = if started {
                result.await.unwrap().unwrap();
                let Some(StreamEvent::Error { error, fatal: true }) = rx.recv().await else {
                    panic!("missing error")
                };
                error
            } else {
                result.await.unwrap().unwrap_err()
            };
            assert_eq!(error.code, ErrorCode::ProviderTaskFailed);
            assert_eq!(error.message, "热词权重无效");
            let upstream = error.upstream.unwrap();
            assert_eq!(upstream.code.as_deref(), Some("BadWeight"));
            assert_eq!(upstream.body.as_ref(), Some(&body));
        }
    }

    #[tokio::test]
    async fn run_aliyun_stream_sends_run_task_audio_and_finishes() {
        for model in ["paraformer-realtime-v2", "custom-future-model"] {
            check_aliyun_stream(model).await;
        }
    }

    async fn check_aliyun_stream(model: &str) {
        let (out_tx, mut out_rx) = mpsc::channel(8);
        let (in_tx, in_rx) = mpsc::channel(8);
        let transport = ChannelDuplex {
            out: out_tx,
            inbound: in_rx,
        };
        let (input_tx, input_rx) = mpsc::channel(8);
        let (events_tx, events) = EventStream::channel(8);
        let (meter, mut events_rx) = VoiceMeter::attach(
            events,
            "aliyun",
            "qwen-audio-3.0-asr-flash-streaming",
            Some((16_000, 2)),
            Some(QWEN_STREAM_PRICE),
        );
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let run = build_run_task("t", model, &json!({})).unwrap();
        let finish = build_finish_task("t").unwrap();
        let handle = tokio::spawn(run_aliyun_stream(
            transport, run, finish, input_rx, events_tx, ready_tx, meter,
        ));

        // first frame is the run-task text
        match out_rx.recv().await.unwrap() {
            WsFrame::Text(t) => {
                let task: serde_json::Value = serde_json::from_str(&t).unwrap();
                assert_eq!(task["header"]["action"], "run-task");
                assert_eq!(task["payload"]["model"], model);
            }
            other => panic!("expected run-task, got {other:?}"),
        }
        // audio in -> binary
        input_tx
            .send(SessionInput::Audio(bytes::Bytes::from(vec![0; 3_200])))
            .await
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(20), out_rx.recv())
                .await
                .is_err()
        );
        in_tx
            .send(WsFrame::Text(event("task-started", None, false)))
            .await
            .unwrap();
        ready_rx.await.unwrap().unwrap();
        assert!(matches!(out_rx.recv().await.unwrap(), WsFrame::Binary(_)));

        // a committed result, then task-finished -> Stable + Turn, then SessionClosed
        in_tx
            .send(WsFrame::Text(event("result-generated", Some("done"), true)))
            .await
            .unwrap();
        for seconds in [1, 2] {
            let mut result: Value =
                serde_json::from_str(&event("result-generated", None, false)).unwrap();
            result["payload"]["usage"] = json!({"duration": seconds});
            in_tx.send(WsFrame::Text(result.to_string())).await.unwrap();
        }
        in_tx
            .send(WsFrame::Text(event("task-finished", None, false)))
            .await
            .unwrap();
        assert!(matches!(
            events_rx.next().await.unwrap(),
            StreamEvent::Transcript {
                stability: TranscriptStability::Committed,
                ..
            }
        ));
        assert!(matches!(
            events_rx.next().await.unwrap(),
            StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech { .. })
        ));
        while events_rx.next().await.is_some() {}
        handle.await.unwrap();
        let usage = events_rx.take_voice_usage().await.unwrap();
        assert_eq!(usage.outcome, orchest_protocol::VoiceOutcome::Completed);
        assert_eq!(
            usage.audio_duration_ms,
            Some(orchest_protocol::VoiceQuantity {
                value: 2_000,
                source: orchest_protocol::VoiceUsageSource::ProviderBilled,
            })
        );
        assert!(usage.cost_estimate.is_some());
        assert!(events_rx.take_voice_usage().await.is_none());
    }

    #[tokio::test]
    async fn run_aliyun_stream_emits_fatal_error_on_eof_before_terminal() {
        let (out_tx, mut out_rx) = mpsc::channel(8);
        let (in_tx, in_rx) = mpsc::channel(8);
        let transport = ChannelDuplex {
            out: out_tx,
            inbound: in_rx,
        };
        let (_input_tx, input_rx) = mpsc::channel(8);
        let (events_tx, events) = EventStream::channel(8);
        let (meter, mut events_rx) = VoiceMeter::attach(
            events,
            "aliyun",
            "qwen-audio-3.0-asr-flash-streaming",
            Some((16_000, 2)),
            Some(QWEN_STREAM_PRICE),
        );
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let run = build_run_task("t", "m", &json!({})).unwrap();
        let finish = build_finish_task("t").unwrap();
        let handle = tokio::spawn(run_aliyun_stream(
            transport, run, finish, input_rx, events_tx, ready_tx, meter,
        ));

        assert!(matches!(out_rx.recv().await, Some(WsFrame::Text(_))));
        in_tx
            .send(WsFrame::Text(event("task-started", None, false)))
            .await
            .unwrap();
        ready_rx.await.unwrap().unwrap();
        drop(in_tx);

        assert!(matches!(
            events_rx.next().await,
            Some(StreamEvent::Error {
                fatal: true,
                error: ProtocolError {
                    code: ErrorCode::ProviderStreamError,
                    ..
                }
            })
        ));
        handle.await.unwrap();
        let usage = events_rx.take_voice_usage().await.unwrap();
        assert_eq!(usage.outcome, orchest_protocol::VoiceOutcome::Failed);
        assert_eq!(usage.audio_duration_ms, None);
        assert!(usage.cost_estimate.is_none());
    }

    #[tokio::test]
    async fn run_aliyun_stream_answers_finalize_with_unsupported_option() {
        let (out_tx, mut out_rx) = mpsc::channel(8);
        let (in_tx, in_rx) = mpsc::channel(8);
        let transport = ChannelDuplex {
            out: out_tx,
            inbound: in_rx,
        };
        let (input_tx, input_rx) = mpsc::channel(8);
        let (events_tx, mut events_rx) = mpsc::channel(8);
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let run = build_run_task("t", "m", &json!({})).unwrap();
        let finish = build_finish_task("t").unwrap();
        let _handle = tokio::spawn(run_aliyun_stream(
            transport,
            run,
            finish,
            input_rx,
            events_tx,
            ready_tx,
            VoiceMeter::default(),
        ));
        assert!(matches!(out_rx.recv().await.unwrap(), WsFrame::Text(_)));
        in_tx
            .send(WsFrame::Text(event("task-started", None, false)))
            .await
            .unwrap();
        ready_rx.await.unwrap().unwrap();

        input_tx.send(SessionInput::Finalize).await.unwrap();
        crate::asr::assert_finalize_error(
            &events_rx.recv().await.unwrap(),
            ErrorCode::UnsupportedOption,
        );
        // the session stays open: no finish-task was sent, and audio still flows
        assert!(
            tokio::time::timeout(Duration::from_millis(20), out_rx.recv())
                .await
                .is_err()
        );
        input_tx
            .send(SessionInput::Audio(bytes::Bytes::from_static(b"pcm")))
            .await
            .unwrap();
        assert!(matches!(out_rx.recv().await.unwrap(), WsFrame::Binary(_)));
    }
}
