//! Soniox streaming-ASR token codec (Issue 006). Ported from
//! `agent-runtime-asr-providers`'s `providers/soniox/mod.rs` parsing, over the
//! spine [`ProtocolError`] / [`StreamEvent`].
//!
//! Soniox streams **tokens**: each carries `text` and an `is_final` flag, so one
//! message mixes a committed prefix (final tokens) and a revisable tail
//! (non-final tokens). `finished` marks end of stream. Audio out is binary; this
//! module owns the inbound JSON → unified-event projection (the live `Asr` impl
//! wraps it once the transport carries both binary audio and text frames).

use crate::metering::VoiceMeter;
use async_trait::async_trait;
use orchest_protocol::AsrCapability;
use orchest_protocol::{
    Asr, Capability, CapabilityDescriptor, ErrorCode, EventStream, Language, LifecycleEvent,
    Modality, ProtocolError, RealtimeHandle, SegmentRef, SessionInput, StreamEvent,
    StreamingTranscribeRequest, TranscribeRequest, TranscribeResult, TranscriptStability,
    TranscriptUpdateKind,
};
use orchest_provider_core::catalog::AsrCatalogExt;
use orchest_provider_core::registry::ProviderConfig;
use orchest_provider_core::ws::{connect_async, tungstenite};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::transport::{ByteDuplex, WsDuplex, WsFrame};

const DEFAULT_WS_URL: &str = "wss://stt-rt.soniox.com/transcribe-websocket";

/// Whether this dialect honours `SessionInput::Finalize`: it sends Soniox's
/// manual finalization request, answered by a final `<fin>` token, without
/// closing the stream (<https://soniox.com/docs/stt/rt/manual-finalization>).
pub const CLIENT_FINALIZE: bool = true;

pub(crate) const CATALOG_EXT: AsrCatalogExt = AsrCatalogExt::direct(
    "soniox_realtime_ws",
    &[
        AsrCapability::CommittedAppend,
        AsrCapability::ServerEndpointing,
        AsrCapability::ClientFinalize,
    ],
);

/// The manual-finalization control text frame.
pub const FINALIZE_FRAME: &str = r#"{"type":"finalize"}"#;

/// Final marker token: the end of an utterance found by endpoint detection
/// (<https://soniox.com/docs/stt/rt/endpoint-detection>).
pub const END_TOKEN: &str = "<end>";

/// Final marker token: a manual finalization is complete.
pub const FIN_TOKEN: &str = "<fin>";

/// One run of the committed side of a Soniox message, in wire order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinalPiece {
    /// Concatenated consecutive `is_final` text tokens.
    Text(String),
    /// An `<end>` token (endpoint detection).
    Endpoint,
    /// A `<fin>` token (manual finalization complete).
    Finalized,
}

/// A decoded Soniox inbound message.
#[derive(Debug, PartialEq)]
pub enum SonioxMessage {
    Tokens {
        /// The `is_final` tokens (committed text and markers), in order.
        finals: Vec<FinalPiece>,
        /// Concatenated non-final tokens (revisable).
        provisional_text: String,
        /// End of stream.
        finished: bool,
    },
    Error(super::UpstreamError),
    /// No tokens and not finished — nothing to surface.
    Ignored,
}

/// Parse one Soniox text message into [`SonioxMessage`]. An `error_code` yields
/// `Error`; a message with no tokens that is not `finished` is `Ignored`.
#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (matches the workspace error convention)
pub fn parse_message(text: &str) -> Result<SonioxMessage, ProtocolError> {
    parse_message_with_usage(text).map(|(message, _)| message)
}

#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context
fn parse_message_with_usage(text: &str) -> Result<(SonioxMessage, Option<u64>), ProtocolError> {
    let message: RawMessage = serde_json::from_str(text).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ProviderStreamError,
            format!("failed to parse Soniox message: {e}"),
        )
    })?;
    if let Some(code) = message.error_code {
        let error_code = match code {
            SonioxErrorCode::Text(text) => text,
            SonioxErrorCode::Integer(value) => value.to_string(),
        };
        let detail = message
            .error_message
            .unwrap_or_else(|| "stream error".into());
        return Ok((
            SonioxMessage::Error(super::UpstreamError::new(
                Some(error_code.clone()),
                format!("soniox error {error_code}: {detail}"),
            )),
            message.total_audio_proc_ms,
        ));
    }
    if message.tokens.is_empty() && !message.finished {
        return Ok((SonioxMessage::Ignored, message.total_audio_proc_ms));
    }
    let mut finals: Vec<FinalPiece> = Vec::new();
    let mut provisional_text = String::new();
    for token in message.tokens {
        if !token.is_final {
            provisional_text.push_str(&token.text);
            continue;
        }
        match token.text.as_str() {
            END_TOKEN => finals.push(FinalPiece::Endpoint),
            FIN_TOKEN => finals.push(FinalPiece::Finalized),
            text => match finals.last_mut() {
                Some(FinalPiece::Text(run)) => run.push_str(text),
                _ => finals.push(FinalPiece::Text(text.to_string())),
            },
        }
    }
    Ok((
        SonioxMessage::Tokens {
            finals,
            provisional_text,
            finished: message.finished,
        },
        message.total_audio_proc_ms,
    ))
}

/// Prefix of the committed segment of each Turn (`final{n}`): final tokens
/// arrive as increments, so they `Append` to it.
pub const FINAL_SEGMENT_PREFIX: &str = "final";

/// Prefix of the revisable non-final tail of each Turn (`tail{n}`): each
/// message's tail is a full snapshot of the current hypothesis, replacing the
/// previous one.
pub const TAIL_SEGMENT_PREFIX: &str = "tail";

/// Stateful projector of Soniox messages onto unified events.
///
/// Committed tokens → an `Append` `Committed` `Transcript` on `final{n}`; the
/// revisable tail → a `Snapshot` `Provisional` `Transcript` on `tail{n}`. An
/// `<end>` token is the Turn (`EndOfSpeech` on `final{n}`) and starts Turn
/// `n + 1`; a `<fin>` token does the same and always answers the client's
/// `Finalize`, with segment `None` when nothing was committed. `finished` ends
/// any pending Turn, then emits `SessionClosed`. An `Error` becomes a single
/// fatal `Error`.
#[derive(Debug, Default)]
pub struct SonioxMapper {
    turn: u64,
    /// Whether `final{turn}` has received any Stable text.
    has_stable: bool,
    /// Whether the last mapped message carried `<fin>`, the answer to a
    /// client `Finalize`.
    answered_finalize: bool,
}

impl SonioxMapper {
    pub fn new() -> Self {
        Self::default()
    }

    fn segment(&self, prefix: &str, update_kind: TranscriptUpdateKind) -> Option<SegmentRef> {
        Some(SegmentRef {
            segment_id: Some(format!("{prefix}{}", self.turn)),
            update_kind,
        })
    }

    /// End the current Turn; `always` answers a `Finalize` even when nothing
    /// was committed.
    fn end_turn(&mut self, always: bool, events: &mut Vec<StreamEvent>) {
        if !self.has_stable && !always {
            return;
        }
        let segment = self
            .has_stable
            .then(|| self.segment(FINAL_SEGMENT_PREFIX, TranscriptUpdateKind::Append))
            .flatten();
        events.push(StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech {
            segment,
        }));
        if self.has_stable {
            self.turn += 1;
            self.has_stable = false;
        }
    }

    /// The events that end a session the upstream closed without
    /// `finished`: the Turn for Stable text still waiting for one.
    pub fn close(&mut self) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        self.end_turn(false, &mut events);
        events
    }

    /// Whether the message mapped last answered a client `Finalize`; reading
    /// it clears it.
    pub fn take_finalize_answer(&mut self) -> bool {
        std::mem::take(&mut self.answered_finalize)
    }

    pub fn map(&mut self, message: SonioxMessage) -> Vec<StreamEvent> {
        self.answered_finalize = false;
        match message {
            SonioxMessage::Tokens {
                finals,
                provisional_text,
                finished,
            } => {
                let mut events = Vec::new();
                for piece in finals {
                    match piece {
                        FinalPiece::Text(text) if !text.is_empty() => {
                            events.push(StreamEvent::Transcript {
                                text,
                                stability: TranscriptStability::Committed,
                                segment: self
                                    .segment(FINAL_SEGMENT_PREFIX, TranscriptUpdateKind::Append),
                            });
                            self.has_stable = true;
                        }
                        FinalPiece::Text(_) => {}
                        FinalPiece::Endpoint => self.end_turn(false, &mut events),
                        FinalPiece::Finalized => {
                            self.answered_finalize = true;
                            self.end_turn(true, &mut events);
                        }
                    }
                }
                if !provisional_text.is_empty() {
                    events.push(StreamEvent::Transcript {
                        text: provisional_text,
                        stability: TranscriptStability::Provisional,
                        segment: self.segment(TAIL_SEGMENT_PREFIX, TranscriptUpdateKind::Snapshot),
                    });
                }
                if finished {
                    self.end_turn(false, &mut events);
                    events.push(StreamEvent::Lifecycle(LifecycleEvent::SessionClosed));
                }
                events
            }
            SonioxMessage::Error(error) => vec![error.into_event("soniox")],
            SonioxMessage::Ignored => Vec::new(),
        }
    }
}

// Soniox returns both JSON integers and string codes. Preserve string codes
// verbatim and normalize integers to the protocol's string representation.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum SonioxErrorCode {
    Text(String),
    Integer(i64),
}

#[derive(Debug, Deserialize)]
struct RawMessage {
    total_audio_proc_ms: Option<u64>,
    #[serde(default)]
    tokens: Vec<Token>,
    #[serde(default)]
    finished: bool,
    #[serde(default)]
    error_code: Option<SonioxErrorCode>,
    #[serde(default)]
    error_message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Token {
    text: String,
    #[serde(default)]
    is_final: bool,
}

// ---------------------------------------------------------------------------
// Streaming loop + the spine `Asr` impl
// ---------------------------------------------------------------------------

/// Soniox's first frame is a text config carrying the api_key/model; audio then
/// streams as binary. Build that config frame, merging the request's `options`.
fn build_config_frame(api_key: &str, model: &str, options: &Value) -> String {
    let mut value = serde_json::json!({
        "api_key": api_key,
        "model": model,
        "audio_format": "pcm_s16le",
        "sample_rate": 16000,
        "num_channels": 1,
        "enable_endpoint_detection": true,
    });
    if let Some(overrides) = options.as_object() {
        for (key, v) in overrides {
            value[key] = v.clone();
        }
    }
    value.to_string()
}

/// Drive one soniox streaming session over `transport`: send the `config_frame`
/// (text) first, then client audio as **binary**; `Finalize` sends the manual
/// finalization request; an empty binary frame signals end of audio. Inbound
/// **text** token messages project via [`SonioxMapper`].
/// Ends on `finished`, a fatal error, or transport EOF.
pub async fn run_soniox_stream<T: ByteDuplex>(
    mut transport: T,
    config_frame: String,
    mut input: mpsc::Receiver<SessionInput>,
    events: impl Into<super::control::Output>,
    mut meter: VoiceMeter,
) {
    let events = events.into();
    if transport.send(WsFrame::Text(config_frame)).await.is_err() {
        return;
    }
    let mut mapper = SonioxMapper::new();
    let mut input_open = true;
    let mut finalize = super::FinalizeWatch::default();
    loop {
        tokio::select! {
            maybe_input = input.recv(), if input_open => match maybe_input {
                Some(SessionInput::Audio(bytes)) => {
                    if transport.send(WsFrame::Binary(bytes.to_vec())).await.is_err() {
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
                    if transport.send(WsFrame::Binary(Vec::new())).await.is_ok() { events.trace.mark("finish_sent_ms"); } // end-of-audio
                }
                Some(SessionInput::Finalize) => {
                    if transport.send(WsFrame::Text(FINALIZE_FRAME.to_string())).await.is_err() {
                        break;
                    }
                    finalize.sent();
                }
                Some(_) => {}
            },
            () = finalize.expired(), if finalize.is_pending() => {
                if events.send(finalize.expire("soniox")).await.is_err() {
                    return;
                }
            }
            maybe_frame = transport.recv() => match maybe_frame.as_ref().and_then(WsFrame::as_text) {
                Some(text) => match parse_message_with_usage(text) {
                    Ok((message, reported_ms)) => {
                        meter.reported_audio(reported_ms.map(|value| orchest_protocol::VoiceQuantity {
                            value, source: orchest_protocol::VoiceUsageSource::ProviderReported,
                        }));
                        let is_error = matches!(&message, SonioxMessage::Error(_));
                        let terminal = matches!(
                            &message,
                            SonioxMessage::Tokens { finished: true, .. } | SonioxMessage::Error(_)
                        );
                        let mapped = mapper.map(message);
                        let mut mapped = finalize.settle(mapper.take_finalize_answer(), mapped);
                        if is_error {
                            mapped = finalize.upstream_failed(mapped);
                        } else if terminal {
                            meter.complete();
                            // `finished`: answer what is still pending
                            // before the mapper's `SessionClosed`.
                            let at = mapped.len().saturating_sub(1);
                            mapped.splice(at..at, finalize.closed("soniox"));
                        }
                        for event in mapped {
                            if events.send(event).await.is_err() {
                                return;
                            }
                        }
                        if terminal {
                            break;
                        }
                    }
                    Err(error) => {
                        let mut closing = finalize.closed("soniox");
                        closing.push(StreamEvent::Error { error, fatal: true });
                        for event in closing {
                            if events.send(event).await.is_err() {
                                return;
                            }
                        }
                        break;
                    }
                },
                None => match maybe_frame {
                    Some(_) => continue, // binary frame (unexpected) — ignore
                    None => {
                        // EOF without `finished`: end the session the same way.
                        let mut closing = mapper.close();
                        closing.extend(finalize.closed("soniox"));
                        closing.push(StreamEvent::Lifecycle(LifecycleEvent::SessionClosed));
                        for event in closing {
                            if events.send(event).await.is_err() {
                                return;
                            }
                        }
                        break;
                    }
                },
            },
        }
    }
}

/// Soniox streaming-ASR configuration.
#[derive(Debug, Clone)]
pub struct SonioxAsrConfig {
    pub model: String,
    pub ws_url: String,
    pub api_key: String,
}

/// The soniox streaming ASR provider as the spine [`Asr`].
pub struct SonioxAsr {
    config: SonioxAsrConfig,
}

impl SonioxAsr {
    pub fn new(config: SonioxAsrConfig) -> Self {
        Self { config }
    }
}

fn host_of(url: &str) -> &str {
    url.strip_prefix("wss://")
        .or_else(|| url.strip_prefix("ws://"))
        .and_then(|s| s.split(['/', '?']).next())
        .unwrap_or("stt-rt.soniox.com")
}

/// The static descriptor the registry filters on for the soniox dialect.
pub fn entry_descriptor() -> CapabilityDescriptor {
    CapabilityDescriptor::new("soniox", "stt-rt-v5", Capability::Asr)
        .streaming(true)
        .duplex(true)
        .with_input_modalities([Modality::Audio])
        .with_output_modalities([Modality::Text])
        .with_ext(CATALOG_EXT.to_descriptor_ext())
}

/// Build a [`SonioxAsr`] from a registry [`ProviderConfig`].
#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (matches the workspace error convention)
pub fn from_provider_config(cfg: &ProviderConfig) -> Result<SonioxAsr, ProtocolError> {
    let api_key = cfg
        .api_key
        .clone()
        .ok_or_else(|| ProtocolError::new(ErrorCode::MissingApiKey, "soniox requires api_key"))?;
    let model = if cfg.model.is_empty() {
        "stt-rt-v5".to_string()
    } else {
        cfg.model.clone()
    };
    let ws_url = cfg
        .api_url
        .clone()
        .unwrap_or_else(|| DEFAULT_WS_URL.to_string());
    Ok(SonioxAsr::new(SonioxAsrConfig {
        model,
        ws_url,
        api_key,
    }))
}

#[async_trait]
impl Asr for SonioxAsr {
    fn provider_name(&self) -> &str {
        "soniox"
    }

    fn model_name(&self) -> &str {
        &self.config.model
    }

    fn descriptor(&self) -> CapabilityDescriptor {
        CapabilityDescriptor::new("soniox", self.config.model.clone(), Capability::Asr)
            .streaming(true)
            .duplex(true)
            .with_input_modalities([Modality::Audio])
            .with_output_modalities([Modality::Text])
            .with_ext(CATALOG_EXT.to_descriptor_ext())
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
            "soniox ASR is streaming-only; use start_stream",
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

impl SonioxAsr {
    async fn open_stream(
        &self,
        mut request: StreamingTranscribeRequest,
        control: super::control::Control,
    ) -> Result<RealtimeHandle, ProtocolError> {
        CATALOG_EXT.take_required_capabilities(&mut request.options)?;
        if !self.config.ws_url.starts_with("wss://") {
            return Err(ProtocolError::new(
                ErrorCode::InvalidRequest,
                "WebSocket URL must use wss:// for secure credential transport",
            ));
        }
        let config_frame =
            build_config_frame(&self.config.api_key, &self.config.model, &request.options);
        let ws_request = tungstenite::http::Request::builder()
            .uri(&self.config.ws_url)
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

        let (ws_stream, _response) = connect_async(ws_request).await.map_err(|e| {
            ProtocolError::new(
                ErrorCode::ProviderStreamError,
                format!("Soniox WebSocket connection failed: {e}"),
            )
        })?;
        control.trace.mark("connected_ms");

        let model = request
            .options
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or(&self.config.model);
        let wire_pcm = request
            .options
            .get("audio_format")
            .is_none_or(|format| format.as_str() == Some("pcm_s16le"));
        let rate = request
            .options
            .get("sample_rate")
            .map_or(Some(16_000), Value::as_u64);
        let channels = request
            .options
            .get("num_channels")
            .map_or(Some(1), Value::as_u64);
        let pcm = rate
            .zip(channels)
            .filter(|_| wire_pcm)
            .and_then(|(rate, channels)| crate::metering::pcm16(request.format, rate, channels));
        let (input_tx, input_rx) = mpsc::channel(32);
        let (events_tx, events) = EventStream::channel(64);
        let (meter, events) = VoiceMeter::attach(events, "soniox", model, pcm, None);
        control.trace.mark("ready_ms");
        control.spawn(events_tx, meter, |events_tx, meter| {
            run_soniox_stream(
                crate::fixture::live(WsDuplex::new(ws_stream)),
                config_frame,
                input_rx,
                events_tx,
                meter,
            )
        });
        Ok(RealtimeHandle {
            input: input_tx,
            events,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tokens_msg(tokens: &[(&str, bool)], finished: bool) -> String {
        let tokens: Vec<_> = tokens
            .iter()
            .map(|(t, f)| json!({"text": t, "is_final": f}))
            .collect();
        json!({"tokens": tokens, "finished": finished}).to_string()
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

    #[tokio::test]
    async fn run_soniox_stream_sends_config_audio_and_finishes() {
        let (out_tx, mut out_rx) = mpsc::channel(8);
        let (in_tx, in_rx) = mpsc::channel(8);
        let transport = ChannelDuplex {
            out: out_tx,
            inbound: in_rx,
        };
        let (input_tx, input_rx) = mpsc::channel(8);
        let (events_tx, mut events_rx) = mpsc::channel(8);
        let config = build_config_frame("k", "stt-rt-v5", &json!({}));
        let handle = tokio::spawn(run_soniox_stream(
            transport,
            config,
            input_rx,
            events_tx,
            VoiceMeter::default(),
        ));

        // first frame is the text config carrying the api_key
        match out_rx.recv().await.unwrap() {
            WsFrame::Text(t) => assert!(t.contains("api_key")),
            other => panic!("expected config text frame, got {other:?}"),
        }

        // audio in -> binary
        input_tx
            .send(SessionInput::Audio(bytes::Bytes::from_static(b"pcm")))
            .await
            .unwrap();
        assert!(matches!(out_rx.recv().await.unwrap(), WsFrame::Binary(_)));

        // a finished token message -> Committed transcript + EndOfSpeech, then ends
        in_tx
            .send(WsFrame::Text(tokens_msg(&[("done", true)], true)))
            .await
            .unwrap();
        assert!(matches!(
            events_rx.recv().await.unwrap(),
            StreamEvent::Transcript {
                stability: TranscriptStability::Committed,
                ..
            }
        ));
        assert!(matches!(
            events_rx.recv().await.unwrap(),
            StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech { .. })
        ));
        handle.await.unwrap(); // terminated on `finished`
    }

    #[tokio::test]
    async fn eof_answers_a_pending_finalize_and_closes_the_session() {
        let (out_tx, mut out_rx) = mpsc::channel(8);
        let (in_tx, in_rx) = mpsc::channel(8);
        let transport = ChannelDuplex {
            out: out_tx,
            inbound: in_rx,
        };
        let (input_tx, input_rx) = mpsc::channel(8);
        let (events_tx, mut events_rx) = mpsc::channel(8);
        let config = build_config_frame("k", "stt-rt-v5", &json!({}));
        let handle = tokio::spawn(run_soniox_stream(
            transport,
            config,
            input_rx,
            events_tx,
            VoiceMeter::default(),
        ));
        out_rx.recv().await.unwrap(); // config

        in_tx
            .send(WsFrame::Text(tokens_msg(&[("hello", true)], false)))
            .await
            .unwrap();
        input_tx.send(SessionInput::Finalize).await.unwrap();
        out_rx.recv().await.unwrap();
        drop(in_tx); // the upstream closes without `<fin>` or `finished`

        assert!(matches!(
            events_rx.recv().await.unwrap(),
            StreamEvent::Transcript {
                stability: TranscriptStability::Committed,
                ..
            }
        ));
        assert!(matches!(
            events_rx.recv().await.unwrap(),
            StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech { segment: Some(_) })
        ));
        crate::asr::assert_finalize_error(
            &events_rx.recv().await.unwrap(),
            ErrorCode::ProviderStreamError,
        );
        assert_eq!(
            events_rx.recv().await.unwrap(),
            StreamEvent::Lifecycle(LifecycleEvent::SessionClosed)
        );
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn finished_answers_a_pending_finalize_before_session_closed() {
        let (out_tx, mut out_rx) = mpsc::channel(8);
        let (in_tx, in_rx) = mpsc::channel(8);
        let transport = ChannelDuplex {
            out: out_tx,
            inbound: in_rx,
        };
        let (input_tx, input_rx) = mpsc::channel(8);
        let (events_tx, mut events_rx) = mpsc::channel(8);
        let config = build_config_frame("k", "stt-rt-v5", &json!({}));
        let handle = tokio::spawn(run_soniox_stream(
            transport,
            config,
            input_rx,
            events_tx,
            VoiceMeter::default(),
        ));
        out_rx.recv().await.unwrap(); // config

        input_tx.send(SessionInput::Finalize).await.unwrap();
        out_rx.recv().await.unwrap();
        in_tx
            .send(WsFrame::Text(tokens_msg(&[], true)))
            .await
            .unwrap();
        crate::asr::assert_finalize_error(
            &events_rx.recv().await.unwrap(),
            ErrorCode::ProviderStreamError,
        );
        assert_eq!(
            events_rx.recv().await.unwrap(),
            StreamEvent::Lifecycle(LifecycleEvent::SessionClosed)
        );
        handle.await.unwrap();
    }

    #[test]
    fn parses_mixed_final_and_provisional_tokens() {
        let raw = tokens_msg(&[("hello ", true), ("wor", false)], false);
        assert_eq!(
            parse_message(&raw).unwrap(),
            SonioxMessage::Tokens {
                finals: vec![FinalPiece::Text("hello ".into())],
                provisional_text: "wor".into(),
                finished: false,
            }
        );
    }

    #[test]
    fn parses_marker_tokens_in_order() {
        let raw = tokens_msg(
            &[
                ("a", true),
                ("b", true),
                ("<end>", true),
                ("c", true),
                ("<fin>", true),
            ],
            false,
        );
        assert_eq!(
            parse_message(&raw).unwrap(),
            SonioxMessage::Tokens {
                finals: vec![
                    FinalPiece::Text("ab".into()),
                    FinalPiece::Endpoint,
                    FinalPiece::Text("c".into()),
                    FinalPiece::Finalized,
                ],
                provisional_text: String::new(),
                finished: false,
            }
        );
    }

    #[test]
    fn empty_unfinished_message_is_ignored() {
        assert_eq!(
            parse_message(&json!({"tokens": []}).to_string()).unwrap(),
            SonioxMessage::Ignored
        );
    }

    // Redacted fields from the live #353 response, including the numeric code.
    const BALANCE_ERROR: &str = r#"{
        "tokens": [], "error_code": 402,
        "error_message": "Organization balance exhausted. Please either add funds manually or enable autopay."
    }"#;

    #[test]
    fn numeric_code_preserves_the_provider_error() {
        let SonioxMessage::Error(error) = parse_message(BALANCE_ERROR).unwrap() else {
            panic!("expected Soniox error");
        };
        assert_eq!(error.code.as_deref(), Some("402"));
        assert!(error.message.contains("Organization balance exhausted"));
    }

    #[test]
    fn null_code_is_absent_but_invalid_types_fail_parsing() {
        assert_eq!(
            parse_message(r#"{"error_code":null}"#).unwrap(),
            SonioxMessage::Ignored
        );
        for code in [json!(false), json!(402.5), json!([]), json!({})] {
            let raw = json!({"error_code":code}).to_string();
            assert_eq!(
                parse_message(&raw).unwrap_err().code,
                ErrorCode::ProviderStreamError
            );
        }
    }

    #[tokio::test]
    async fn numeric_error_answers_each_pending_finalize_before_fatal() {
        let (out, mut sent) = mpsc::channel(8);
        let (in_tx, inbound) = mpsc::channel(8);
        let (input, input_rx) = mpsc::channel(8);
        let (events_tx, mut events) = mpsc::channel(8);
        let handle = tokio::spawn(run_soniox_stream(
            ChannelDuplex { out, inbound },
            "{}".into(),
            input_rx,
            events_tx,
            VoiceMeter::default(),
        ));
        sent.recv().await.unwrap(); // config
        for _ in 0..2 {
            input.send(SessionInput::Finalize).await.unwrap();
            assert_eq!(
                sent.recv().await.unwrap(),
                WsFrame::Text(FINALIZE_FRAME.into())
            );
        }
        in_tx
            .send(WsFrame::Text(BALANCE_ERROR.into()))
            .await
            .unwrap();
        drop(in_tx);
        for terminal in [false, false, true] {
            let event = events.recv().await.unwrap();
            if !terminal {
                crate::asr::assert_finalize_error(&event, ErrorCode::ProviderTaskFailed);
            }
            let StreamEvent::Error { error, fatal } = event else {
                panic!("expected error");
            };
            assert_eq!(fatal, terminal);
            assert_eq!(error.code, ErrorCode::ProviderTaskFailed);
            assert_eq!(error.provider.as_deref(), Some("soniox"));
            assert_eq!(
                error.diagnostic_metadata.get("operation").is_none(),
                terminal
            );
            let upstream = error.upstream.unwrap();
            assert_eq!(upstream.code.as_deref(), Some("402"));
            assert!(upstream
                .message
                .as_deref()
                .unwrap()
                .contains("Organization balance exhausted"));
        }
        assert!(events.recv().await.is_none());
        handle.await.unwrap();
    }

    #[test]
    fn error_code_becomes_error() {
        let raw = json!({"error_code": "401", "error_message": "bad key"}).to_string();
        match parse_message(&raw).unwrap() {
            SonioxMessage::Error(e) => {
                assert!(e.message.contains("401") && e.message.contains("bad key"));
                assert_eq!(e.code.as_deref(), Some("401"));
            }
            other => panic!("expected Error, got {other:?}"),
        }
    }

    fn segment_id(event: &StreamEvent) -> Option<&str> {
        match event {
            StreamEvent::Transcript { segment, .. }
            | StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech { segment }) => segment
                .as_ref()
                .and_then(|segment| segment.segment_id.as_deref()),
            _ => None,
        }
    }

    #[test]
    fn map_emits_committed_provisional_turn_and_close() {
        let mut mapper = SonioxMapper::new();
        let events = mapper
            .map(parse_message(&tokens_msg(&[("hello", true), ("world", false)], true)).unwrap());
        assert!(matches!(
            &events[0],
            StreamEvent::Transcript {
                stability: TranscriptStability::Committed,
                segment: Some(SegmentRef {
                    update_kind: TranscriptUpdateKind::Append,
                    ..
                }),
                ..
            }
        ));
        assert_eq!(segment_id(&events[0]), Some("final0"));
        assert!(matches!(
            &events[1],
            StreamEvent::Transcript {
                stability: TranscriptStability::Provisional,
                segment: Some(SegmentRef {
                    update_kind: TranscriptUpdateKind::Snapshot,
                    ..
                }),
                ..
            }
        ));
        assert_eq!(segment_id(&events[1]), Some("tail0"));
        assert!(matches!(
            &events[2],
            StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech { .. })
        ));
        assert_eq!(segment_id(&events[2]), Some("final0"));
        assert!(matches!(
            &events[3],
            StreamEvent::Lifecycle(LifecycleEvent::SessionClosed)
        ));
    }

    #[test]
    fn endpoint_ends_the_turn_and_starts_the_next() {
        let mut mapper = SonioxMapper::new();
        let events = mapper.map(
            parse_message(&tokens_msg(
                &[("hi", true), ("<end>", true), ("ne", false)],
                false,
            ))
            .unwrap(),
        );
        assert_eq!(events.len(), 3);
        assert_eq!(segment_id(&events[0]), Some("final0"));
        assert!(matches!(
            &events[1],
            StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech { .. })
        ));
        assert_eq!(segment_id(&events[1]), Some("final0"));
        // the tail after the endpoint belongs to the next turn
        assert_eq!(segment_id(&events[2]), Some("tail1"));
        // an endpoint with nothing committed is not a Turn
        assert!(mapper
            .map(parse_message(&tokens_msg(&[("<end>", true)], false)).unwrap())
            .is_empty());
    }

    #[test]
    fn fin_always_answers_finalize() {
        let mut mapper = SonioxMapper::new();
        let events = mapper.map(parse_message(&tokens_msg(&[("<fin>", true)], false)).unwrap());
        assert!(matches!(
            events.as_slice(),
            [StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech {
                segment: None
            })]
        ));
    }

    #[test]
    fn map_error_is_fatal() {
        let events = SonioxMapper::new().map(SonioxMessage::Error(
            super::super::UpstreamError::new(None, "boom"),
        ));
        assert!(matches!(events[0], StreamEvent::Error { fatal: true, .. }));
    }

    #[tokio::test]
    async fn finalize_sends_manual_finalization_and_keeps_the_stream_open() {
        let (out_tx, mut out_rx) = mpsc::channel(8);
        let (in_tx, in_rx) = mpsc::channel(8);
        let transport = ChannelDuplex {
            out: out_tx,
            inbound: in_rx,
        };
        let (input_tx, input_rx) = mpsc::channel(8);
        let (events_tx, mut events_rx) = mpsc::channel(8);
        let _handle = tokio::spawn(run_soniox_stream(
            transport,
            "{}".to_string(),
            input_rx,
            events_tx,
            VoiceMeter::default(),
        ));
        assert!(matches!(out_rx.recv().await.unwrap(), WsFrame::Text(_)));

        input_tx.send(SessionInput::Finalize).await.unwrap();
        assert_eq!(
            out_rx.recv().await.unwrap(),
            WsFrame::Text(FINALIZE_FRAME.to_string())
        );
        in_tx
            .send(WsFrame::Text(tokens_msg(
                &[("hi", true), ("<fin>", true)],
                false,
            )))
            .await
            .unwrap();
        assert!(matches!(
            events_rx.recv().await.unwrap(),
            StreamEvent::Transcript {
                stability: TranscriptStability::Committed,
                ..
            }
        ));
        let turn = events_rx.recv().await.unwrap();
        assert!(matches!(
            turn,
            StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech { .. })
        ));
        assert_eq!(segment_id(&turn), Some("final0"));
        input_tx
            .send(SessionInput::Audio(bytes::Bytes::from_static(b"pcm")))
            .await
            .unwrap();
        assert!(matches!(out_rx.recv().await.unwrap(), WsFrame::Binary(_)));
    }

    #[tokio::test(start_paused = true)]
    async fn an_unanswered_finalize_times_out_and_keeps_the_stream_open() {
        let (out_tx, mut out_rx) = mpsc::channel(8);
        let (_in_tx, in_rx) = mpsc::channel(8);
        let transport = ChannelDuplex {
            out: out_tx,
            inbound: in_rx,
        };
        let (input_tx, input_rx) = mpsc::channel(8);
        let (events_tx, mut events_rx) = mpsc::channel(8);
        let _handle = tokio::spawn(run_soniox_stream(
            transport,
            "{}".to_string(),
            input_rx,
            events_tx,
            VoiceMeter::default(),
        ));
        assert!(matches!(out_rx.recv().await.unwrap(), WsFrame::Text(_)));

        input_tx.send(SessionInput::Finalize).await.unwrap();
        assert_eq!(
            out_rx.recv().await.unwrap(),
            WsFrame::Text(FINALIZE_FRAME.to_string())
        );
        crate::asr::assert_finalize_error(&events_rx.recv().await.unwrap(), ErrorCode::Timeout);
        input_tx
            .send(SessionInput::Audio(bytes::Bytes::from_static(b"pcm")))
            .await
            .unwrap();
        assert!(matches!(out_rx.recv().await.unwrap(), WsFrame::Binary(_)));
    }
}
