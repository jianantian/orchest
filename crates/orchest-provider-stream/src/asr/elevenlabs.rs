//! ElevenLabs realtime speech-to-text on the spine (Issue 006). Ported from
//! `agent-runtime-asr-providers`'s `providers/elevenlabs`, over the spine
//! [`ProtocolError`] / [`StreamEvent`].
//!
//! ElevenLabs is an **all-text** WebSocket dialect: client audio is a JSON
//! `input_audio_chunk` carrying base64 PCM; the server replies with
//! `partial_transcript` / `committed_transcript[_with_timestamps]` /
//! `session_started` / `error` JSON messages.

use crate::metering::VoiceMeter;
use async_trait::async_trait;
use base64::Engine;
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
use serde_json::json;
use tokio::sync::mpsc;

use crate::transport::{ByteDuplex, WsDuplex, WsFrame};

const DEFAULT_WS_URL: &str = "wss://api.elevenlabs.io/v1/speech-to-text/realtime";

/// Whether this dialect honours `SessionInput::Finalize`: it sends an empty
/// `input_audio_chunk` with `commit: true`, the native manual commit, which
/// yields a `committed_transcript` without closing the session
/// (<https://elevenlabs.io/docs/eleven-api/guides/how-to/speech-to-text/realtime/event-reference>).
pub const CLIENT_FINALIZE: bool = true;

pub(crate) const CATALOG_EXT: AsrCatalogExt =
    AsrCatalogExt::direct("elevenlabs_realtime_ws", &[AsrCapability::ClientFinalize]);

/// A decoded ElevenLabs inbound message.
#[derive(Debug, PartialEq)]
pub enum ElevenLabsMessage {
    Partial(String),
    Committed(String),
    Error(super::UpstreamError),
    /// `session_started` / unknown — no content.
    Ignored,
}

/// First non-empty string among `keys` in `value`.
fn first_string(value: &serde_json::Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| value.get(k).and_then(|v| v.as_str()))
        .map(ToString::to_string)
}

/// Parse one ElevenLabs text message.
#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (matches the workspace error convention)
pub fn parse_message(text: &str) -> Result<ElevenLabsMessage, ProtocolError> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ProviderStreamError,
            format!("failed to parse ElevenLabs message: {e}"),
        )
    })?;
    let message_type = value
        .get("message_type")
        .or_else(|| value.get("type"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    Ok(match message_type {
        "partial_transcript" => ElevenLabsMessage::Partial(
            first_string(&value, &["text", "transcript"]).unwrap_or_default(),
        ),
        "committed_transcript" | "committed_transcript_with_timestamps" => {
            ElevenLabsMessage::Committed(
                first_string(&value, &["text", "transcript"]).unwrap_or_default(),
            )
        }
        // Every documented error type; ElevenLabs closes the socket after each,
        // so they stay fatal (a throttled commit included).
        "error"
        | "auth_error"
        | "quota_exceeded"
        | "transcriber_error"
        | "input_error"
        | "invalid_request"
        | "commit_throttled"
        | "unaccepted_terms"
        | "rate_limited"
        | "queue_overflow"
        | "resource_exhausted"
        | "session_time_limit_exceeded"
        | "chunk_size_exceeded"
        | "insufficient_audio_activity" => ElevenLabsMessage::Error(super::UpstreamError::new(
            // The generic `error` frame names its code in `error`
            // (`{"message_type":"error","error":"input_error"}`); every other
            // type is its own code.
            match message_type {
                "error" => first_string(&value, &["error"]).or_else(|| Some("error".into())),
                code => Some(code.to_string()),
            },
            first_string(&value, &["message", "error", "detail"])
                .unwrap_or_else(|| format!("ElevenLabs stream error: {message_type}")),
        )),
        _ => ElevenLabsMessage::Ignored,
    })
}

/// Stateful projector of ElevenLabs messages onto unified events. The wire has
/// no segment identity, so a synthesized `s{n}` id (`Snapshot`) is shared by a
/// partial and its committed transcript; the counter advances on each commit.
///
/// A `committed_transcript` is a whole-segment Stable and ElevenLabs has no
/// separate Turn signal, so the mapper synthesizes the Turn (`EndOfSpeech` on
/// the same segment) right after it (ADR-0006 D6). An empty commit that answers
/// a client `Finalize` still yields a Turn, with segment `None`.
#[derive(Debug, Default)]
pub struct ElevenLabsMapper {
    current: u64,
    /// Client commits (`Finalize`) still waiting for their committed transcript.
    pending_finalize: u32,
    /// Whether the last mapped message answered a client `Finalize`.
    answered_finalize: bool,
}

impl ElevenLabsMapper {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record that a client `Finalize` (manual commit) was sent.
    pub fn note_finalize(&mut self) {
        self.pending_finalize += 1;
    }

    fn segment(&self) -> Option<SegmentRef> {
        Some(SegmentRef {
            segment_id: Some(format!("s{}", self.current)),
            update_kind: TranscriptUpdateKind::Snapshot,
        })
    }

    /// Whether the message mapped last was the committed transcript answering
    /// a client commit; reading it clears it.
    pub fn take_finalize_answer(&mut self) -> bool {
        std::mem::take(&mut self.answered_finalize)
    }

    pub fn map(&mut self, message: ElevenLabsMessage) -> Vec<StreamEvent> {
        self.answered_finalize = false;
        match message {
            ElevenLabsMessage::Partial(text) if !text.is_empty() => {
                vec![StreamEvent::Transcript {
                    text,
                    stability: TranscriptStability::Provisional,
                    segment: self.segment(),
                }]
            }
            ElevenLabsMessage::Committed(text) => {
                let answers_finalize = self.pending_finalize > 0;
                self.pending_finalize = self.pending_finalize.saturating_sub(1);
                self.answered_finalize = answers_finalize;
                if text.is_empty() {
                    return if answers_finalize {
                        vec![StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech {
                            segment: None,
                        })]
                    } else {
                        Vec::new()
                    };
                }
                let segment = self.segment();
                self.current += 1;
                vec![
                    StreamEvent::Transcript {
                        text,
                        stability: TranscriptStability::Committed,
                        segment: segment.clone(),
                    },
                    StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech { segment }),
                ]
            }
            ElevenLabsMessage::Error(error) => vec![error.into_event("elevenlabs")],
            _ => Vec::new(),
        }
    }
}

/// Build the `input_audio_chunk` text frame carrying base64 PCM. `commit` flushes
/// the final segment (sent with empty audio on input end).
pub fn build_audio_message(data: &[u8], commit: bool, sample_rate: u32) -> String {
    json!({
        "message_type": "input_audio_chunk",
        "audio_base_64": base64::engine::general_purpose::STANDARD.encode(data),
        "sample_rate": sample_rate,
        "commit": commit,
    })
    .to_string()
}

/// Drive one ElevenLabs session: client audio is sent as `input_audio_chunk`
/// **text** frames (base64); `Finalize` and input end send a `commit` frame.
/// Inbound **text** transcripts project via [`ElevenLabsMapper`]. Ends on a
/// fatal error, or on EOF, which emits `SessionClosed`.
pub async fn run_elevenlabs_stream<T: ByteDuplex>(
    mut transport: T,
    sample_rate: u32,
    mut input: mpsc::Receiver<SessionInput>,
    events: impl Into<super::control::Output>,
    mut meter: VoiceMeter,
) {
    let events = events.into();
    let mut mapper = ElevenLabsMapper::new();
    let mut input_open = true;
    let mut input_finished = false;
    let mut finalize = super::FinalizeWatch::default();
    loop {
        tokio::select! {
            maybe_input = input.recv(), if input_open => match maybe_input {
                Some(SessionInput::Audio(bytes)) => {
                    let frame = build_audio_message(&bytes, false, sample_rate);
                    if transport.send(WsFrame::Text(frame)).await.is_err() {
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
                    input_finished = transport
                        .send(WsFrame::Text(build_audio_message(&[], true, sample_rate)))
                        .await.is_ok();
                    if input_finished { events.trace.mark("finish_sent_ms"); }
                }
                Some(SessionInput::Finalize) => {
                    mapper.note_finalize();
                    let frame = build_audio_message(&[], true, sample_rate);
                    if transport.send(WsFrame::Text(frame)).await.is_err() {
                        break;
                    }
                    finalize.sent();
                }
                Some(_) => {}
            },
            () = finalize.expired(), if finalize.is_pending() => {
                if events.send(finalize.expire("elevenlabs")).await.is_err() {
                    return;
                }
            }
            maybe_frame = transport.recv() => match maybe_frame.as_ref().and_then(WsFrame::as_text) {
                Some(text) => match parse_message(text) {
                    Ok(message) => {
                        let is_error = matches!(message, ElevenLabsMessage::Error(_));
                        let mapped = mapper.map(message);
                        let mut mapped = finalize.settle(mapper.take_finalize_answer(), mapped);
                        if is_error {
                            mapped = finalize.upstream_failed(mapped);
                        }
                        for unified in mapped {
                            if events.send(unified).await.is_err() {
                                return;
                            }
                        }
                        if is_error {
                            break;
                        }
                    }
                    Err(error) => {
                        let mut closing = finalize.closed("elevenlabs");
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
                    Some(_) => continue,
                    None => {
                        if input_finished && !transport.receive_failed() {
                            meter.complete();
                        }
                        let mut closing = finalize.closed("elevenlabs");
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

/// ElevenLabs streaming-ASR configuration.
#[derive(Debug, Clone)]
pub struct ElevenLabsAsrConfig {
    pub model: String,
    pub ws_url: String,
    pub api_key: String,
}

/// The ElevenLabs realtime ASR provider as the spine [`Asr`].
pub struct ElevenLabsAsr {
    config: ElevenLabsAsrConfig,
}

impl ElevenLabsAsr {
    pub fn new(config: ElevenLabsAsrConfig) -> Self {
        Self { config }
    }
}

fn host_of(url: &str) -> &str {
    url.strip_prefix("wss://")
        .or_else(|| url.strip_prefix("ws://"))
        .and_then(|s| s.split(['/', '?']).next())
        .unwrap_or("api.elevenlabs.io")
}

/// The static descriptor the registry filters on for the elevenlabs dialect.
pub fn entry_descriptor() -> CapabilityDescriptor {
    CapabilityDescriptor::new("elevenlabs", "scribe-v2-realtime", Capability::Asr)
        .streaming(true)
        .duplex(true)
        .with_input_modalities([Modality::Audio])
        .with_output_modalities([Modality::Text])
        .with_ext(CATALOG_EXT.to_descriptor_ext())
}

/// Build an [`ElevenLabsAsr`] from a registry [`ProviderConfig`].
#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (matches the workspace error convention)
pub fn from_provider_config(cfg: &ProviderConfig) -> Result<ElevenLabsAsr, ProtocolError> {
    let api_key = cfg.api_key.clone().ok_or_else(|| {
        ProtocolError::new(ErrorCode::MissingApiKey, "elevenlabs requires api_key")
    })?;
    let model = if cfg.model.is_empty() {
        "scribe-v2-realtime".to_string()
    } else {
        cfg.model.clone()
    };
    let ws_url = cfg
        .api_url
        .clone()
        .unwrap_or_else(|| DEFAULT_WS_URL.to_string());
    Ok(ElevenLabsAsr::new(ElevenLabsAsrConfig {
        model,
        ws_url,
        api_key,
    }))
}

#[async_trait]
impl Asr for ElevenLabsAsr {
    fn provider_name(&self) -> &str {
        "elevenlabs"
    }

    fn model_name(&self) -> &str {
        &self.config.model
    }

    fn descriptor(&self) -> CapabilityDescriptor {
        CapabilityDescriptor::new("elevenlabs", self.config.model.clone(), Capability::Asr)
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
            "elevenlabs ASR is streaming-only; use start_stream",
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

impl ElevenLabsAsr {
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
        let model = match self.config.model.as_str() {
            "scribe-v2-realtime" => "scribe_v2_realtime",
            other => other,
        };
        let url = super::model_url(&self.config.ws_url, "model_id", model)?;
        let ws_request = tungstenite::http::Request::builder()
            .uri(&url)
            .header("xi-api-key", &self.config.api_key)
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
                format!("ElevenLabs WebSocket connection failed: {e}"),
            )
        })?;
        control.trace.mark("connected_ms");

        let (input_tx, input_rx) = mpsc::channel(32);
        let (events_tx, events) = EventStream::channel(64);
        let (meter, events) = VoiceMeter::attach(
            events,
            "elevenlabs",
            &self.config.model,
            crate::metering::pcm16(request.format, 16_000, 1),
            None,
        );
        control.trace.mark("ready_ms");
        control.spawn(events_tx, meter, |events_tx, meter| {
            run_elevenlabs_stream(
                crate::fixture::live(WsDuplex::new(ws_stream)),
                16_000,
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

    #[test]
    fn parses_partial_committed_and_error() {
        assert_eq!(
            parse_message(&json!({"message_type": "partial_transcript", "text": "hi"}).to_string())
                .unwrap(),
            ElevenLabsMessage::Partial("hi".into())
        );
        assert_eq!(
            parse_message(
                &json!({"message_type": "committed_transcript", "text": "done"}).to_string()
            )
            .unwrap(),
            ElevenLabsMessage::Committed("done".into())
        );
        match parse_message(
            &json!({"message_type": "auth_error", "message": "bad key"}).to_string(),
        )
        .unwrap()
        {
            ElevenLabsMessage::Error(e) => {
                assert!(e.message.contains("bad key"));
                assert_eq!(e.code.as_deref(), Some("auth_error"));
            }
            other => panic!("expected Error, got {other:?}"),
        }
        assert_eq!(
            parse_message(&json!({"message_type": "session_started"}).to_string()).unwrap(),
            ElevenLabsMessage::Ignored
        );
        // the generic error frame names its code in `error`
        match parse_message(&json!({"message_type": "error", "error": "rate_limited"}).to_string())
            .unwrap()
        {
            ElevenLabsMessage::Error(e) => {
                assert_eq!(e.code.as_deref(), Some("rate_limited"));
                assert_eq!(e.message, "rate_limited");
            }
            other => panic!("expected Error, got {other:?}"),
        }
    }

    #[test]
    fn maps_stability_and_errors() {
        let mut mapper = ElevenLabsMapper::new();
        assert!(matches!(
            mapper
                .map(ElevenLabsMessage::Partial("x".into()))
                .as_slice(),
            [StreamEvent::Transcript {
                stability: TranscriptStability::Provisional,
                ..
            }]
        ));
        assert!(matches!(
            mapper
                .map(ElevenLabsMessage::Committed("x".into()))
                .as_slice(),
            [
                StreamEvent::Transcript {
                    stability: TranscriptStability::Committed,
                    ..
                },
                StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech { .. })
            ]
        ));
        assert!(matches!(
            mapper
                .map(ElevenLabsMessage::Error(super::super::UpstreamError::new(
                    None, "e"
                )))
                .as_slice(),
            [StreamEvent::Error { fatal: true, .. }]
        ));
    }

    #[test]
    fn mapper_shares_counter_id_and_advances_on_commit() {
        let mut mapper = ElevenLabsMapper::new();
        let ids: Vec<String> = [
            ElevenLabsMessage::Partial("he".into()),
            ElevenLabsMessage::Committed("hello".into()),
            ElevenLabsMessage::Partial("wo".into()),
        ]
        .into_iter()
        .map(|m| match mapper.map(m).into_iter().next() {
            Some(StreamEvent::Transcript {
                segment:
                    Some(SegmentRef {
                        segment_id: Some(id),
                        update_kind: TranscriptUpdateKind::Snapshot,
                    }),
                ..
            }) => id,
            other => panic!("expected Transcript with segment, got {other:?}"),
        })
        .collect();
        // A partial and its committed share the id; the next partial advances it.
        assert_eq!(ids, ["s0", "s0", "s1"]);
    }

    #[test]
    fn audio_message_is_base64_json() {
        let msg = build_audio_message(b"abc", false, 16000);
        let value: serde_json::Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(value["message_type"], "input_audio_chunk");
        assert_eq!(
            value["audio_base_64"],
            base64::engine::general_purpose::STANDARD.encode(b"abc")
        );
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
    async fn run_elevenlabs_stream_sends_audio_text_and_maps_committed() {
        let (out_tx, mut out_rx) = mpsc::channel(8);
        let (in_tx, in_rx) = mpsc::channel(8);
        let transport = ChannelDuplex {
            out: out_tx,
            inbound: in_rx,
        };
        let (input_tx, input_rx) = mpsc::channel(8);
        let (events_tx, mut events_rx) = mpsc::channel(8);
        let handle = tokio::spawn(run_elevenlabs_stream(
            transport,
            16000,
            input_rx,
            events_tx,
            VoiceMeter::default(),
        ));

        // audio in -> an input_audio_chunk text frame
        input_tx
            .send(SessionInput::Audio(bytes::Bytes::from_static(b"pcm")))
            .await
            .unwrap();
        match out_rx.recv().await.unwrap() {
            WsFrame::Text(t) => assert!(t.contains("input_audio_chunk")),
            other => panic!("expected audio text frame, got {other:?}"),
        }

        // a committed transcript -> Committed Transcript
        in_tx
            .send(WsFrame::Text(
                json!({"message_type": "committed_transcript", "text": "done"}).to_string(),
            ))
            .await
            .unwrap();
        assert!(matches!(
            events_rx.recv().await.unwrap(),
            StreamEvent::Transcript {
                stability: TranscriptStability::Committed,
                ..
            }
        ));

        drop(in_tx); // server closes -> loop ends
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn finalize_sends_a_commit_and_yields_a_turn() {
        let (out_tx, mut out_rx) = mpsc::channel(8);
        let (in_tx, in_rx) = mpsc::channel(8);
        let transport = ChannelDuplex {
            out: out_tx,
            inbound: in_rx,
        };
        let (input_tx, input_rx) = mpsc::channel(8);
        let (events_tx, mut events_rx) = mpsc::channel(8);
        let _handle = tokio::spawn(run_elevenlabs_stream(
            transport,
            16000,
            input_rx,
            events_tx,
            VoiceMeter::default(),
        ));

        input_tx.send(SessionInput::Finalize).await.unwrap();
        match out_rx.recv().await.unwrap() {
            WsFrame::Text(t) => {
                let value: serde_json::Value = serde_json::from_str(&t).unwrap();
                assert_eq!(value["commit"], json!(true));
                assert_eq!(value["audio_base_64"], json!(""));
            }
            other => panic!("expected commit frame, got {other:?}"),
        }
        in_tx
            .send(WsFrame::Text(
                json!({"message_type": "committed_transcript", "text": ""}).to_string(),
            ))
            .await
            .unwrap();
        assert!(matches!(
            events_rx.recv().await.unwrap(),
            StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech { segment: None })
        ));
        // still open: more audio is accepted
        input_tx
            .send(SessionInput::Audio(bytes::Bytes::from_static(b"pcm")))
            .await
            .unwrap();
        assert!(matches!(out_rx.recv().await.unwrap(), WsFrame::Text(_)));
    }

    #[test]
    fn committed_is_followed_by_a_turn_on_the_same_segment() {
        let mut mapper = ElevenLabsMapper::new();
        let events = mapper.map(ElevenLabsMessage::Committed("hello".into()));
        assert!(matches!(
            events.as_slice(),
            [
                StreamEvent::Transcript {
                    stability: TranscriptStability::Committed,
                    segment: Some(SegmentRef { segment_id: Some(a), .. }),
                    ..
                },
                StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech {
                    segment: Some(SegmentRef { segment_id: Some(b), .. }),
                }),
            ] if a == "s0" && b == "s0"
        ));
        // an empty commit nobody asked for emits nothing
        assert!(mapper
            .map(ElevenLabsMessage::Committed(String::new()))
            .is_empty());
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
        let _handle = tokio::spawn(run_elevenlabs_stream(
            transport,
            16000,
            input_rx,
            events_tx,
            VoiceMeter::default(),
        ));

        input_tx.send(SessionInput::Finalize).await.unwrap();
        assert!(matches!(out_rx.recv().await.unwrap(), WsFrame::Text(_)));
        crate::asr::assert_finalize_error(&events_rx.recv().await.unwrap(), ErrorCode::Timeout);
        input_tx
            .send(SessionInput::Audio(bytes::Bytes::from_static(b"pcm")))
            .await
            .unwrap();
        assert!(matches!(out_rx.recv().await.unwrap(), WsFrame::Text(_)));
    }

    #[tokio::test]
    async fn a_commit_rejection_answers_the_finalize_then_ends_the_session() {
        let (out_tx, mut out_rx) = mpsc::channel(8);
        let (in_tx, in_rx) = mpsc::channel(8);
        let transport = ChannelDuplex {
            out: out_tx,
            inbound: in_rx,
        };
        let (input_tx, input_rx) = mpsc::channel(8);
        let (events_tx, mut events_rx) = mpsc::channel(8);
        let _handle = tokio::spawn(run_elevenlabs_stream(
            transport,
            16000,
            input_rx,
            events_tx,
            VoiceMeter::default(),
        ));

        input_tx.send(SessionInput::Finalize).await.unwrap();
        out_rx.recv().await.unwrap();
        in_tx
            .send(WsFrame::Text(
                json!({"message_type": "commit_throttled"}).to_string(),
            ))
            .await
            .unwrap();
        let answer = events_rx.recv().await.unwrap();
        crate::asr::assert_finalize_error(&answer, ErrorCode::ProviderTaskFailed);
        match events_rx.recv().await.unwrap() {
            StreamEvent::Error { error, fatal } => {
                assert!(fatal);
                let upstream = error.upstream.expect("upstream detail");
                assert_eq!(upstream.code.as_deref(), Some("commit_throttled"));
            }
            other => panic!("expected the fatal error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn eof_answers_a_pending_finalize_before_session_closed() {
        let (out_tx, mut out_rx) = mpsc::channel(8);
        let (in_tx, in_rx) = mpsc::channel(8);
        let transport = ChannelDuplex {
            out: out_tx,
            inbound: in_rx,
        };
        let (input_tx, input_rx) = mpsc::channel(8);
        let (events_tx, mut events_rx) = mpsc::channel(8);
        let _handle = tokio::spawn(run_elevenlabs_stream(
            transport,
            16000,
            input_rx,
            events_tx,
            VoiceMeter::default(),
        ));

        input_tx.send(SessionInput::Finalize).await.unwrap();
        out_rx.recv().await.unwrap();
        drop(in_tx);
        crate::asr::assert_finalize_error(
            &events_rx.recv().await.unwrap(),
            ErrorCode::ProviderStreamError,
        );
        assert_eq!(
            events_rx.recv().await.unwrap(),
            StreamEvent::Lifecycle(LifecycleEvent::SessionClosed)
        );
    }
}
