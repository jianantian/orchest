//! WebSocket-backed TTS dialects (Issue 006).
//!
//! The Volcengine openspeech TTS wire layer is built on the shared
//! [`crate::openspeech`] core, using the event-framing variant: `FLAG_WITH_EVENT`
//! with an `event` number and an optional `session_id`. The `Tts` trait impl and
//! the synthesize/duplex loops sit on top of this codec and land alongside the
//! live transport; minimax-ws TTS follows.

pub mod aliyun;
mod duplex;
pub mod minimax;
pub mod volcengine;

use bytes::Bytes;
use orchest_protocol::{
    AudioFormat, ErrorCode, EventStream, ProtocolError, StreamEvent, SynthesizeRequest,
    SynthesizeResult, VoiceOutcome,
};

use std::future::Future;
use std::time::Duration;

use orchest_protocol::TokenUsage;
use tokio::sync::mpsc;

use crate::transport::{ByteDuplex, WsFrame};

fn model_capabilities(
    mut capabilities: orchest_provider_core::catalog::TtsCatalogExt,
    known: bool,
) -> orchest_provider_core::catalog::TtsCatalogExt {
    if !known {
        capabilities.flush = false;
        capabilities.words = false;
    }
    capabilities
}

/// Own the driver future until it terminates or the caller drops its receiver.
/// Dropping the future also drops any in-flight transport operation.
async fn drive(
    events: &mpsc::Sender<StreamEvent>,
    operation: impl Future<Output = Result<(), ProtocolError>>,
) {
    let result = tokio::select! {
        biased;
        () = events.closed() => return,
        result = operation => result,
    };
    if let Err(error) = result {
        let _ = events.send(StreamEvent::Error { error, fatal: true }).await;
    }
}

async fn receive_frame(transport: &mut impl ByteDuplex) -> Result<WsFrame, ProtocolError> {
    transport
        .recv()
        .await
        .ok_or_else(|| duplex::stream_error("TTS transport closed before provider completion"))
}

async fn wait_for_start(
    transport: &mut impl ByteDuplex,
    mut accepted: impl FnMut(WsFrame) -> Result<bool, ProtocolError>,
) -> Result<(), ProtocolError> {
    tokio::time::timeout(Duration::from_secs(30), async {
        while !accepted(receive_frame(transport).await?)? {}
        Ok(())
    })
    .await
    .map_err(|_| ProtocolError::new(ErrorCode::Timeout, "TTS startup acknowledgement timed out"))?
}

async fn publish(
    events: &mpsc::Sender<StreamEvent>,
    event: StreamEvent,
) -> Result<(), ProtocolError> {
    events
        .send(event)
        .await
        .map_err(|_| duplex::stream_error("TTS event consumer closed"))
}

async fn done(events: &mpsc::Sender<StreamEvent>) -> Result<(), ProtocolError> {
    publish(
        events,
        StreamEvent::Done {
            usage: TokenUsage::default(),
        },
    )
    .await
}

/// Resolve a required non-empty voice from [`SynthesizeRequest`].
///
/// Live stream dialects (aliyun / minimax / volcengine) do not apply a provider
/// default: `voice: None` or `Some("")` means the caller omitted the field and
/// must be rejected with [`ErrorCode::InvalidRequest`] before any provider I/O.
#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (matches the workspace error convention)
pub(crate) fn require_explicit_voice(request: &SynthesizeRequest) -> Result<&str, ProtocolError> {
    match request.voice.as_deref() {
        Some(voice) if !voice.is_empty() => Ok(voice),
        _ => Err(ProtocolError::new(
            ErrorCode::InvalidRequest,
            "SynthesizeRequest.voice is required for this TTS dialect; None/empty is not a provider default — supply an explicit voice id",
        )),
    }
}

pub(crate) async fn collect_synthesis(
    mut stream: EventStream,
    format: AudioFormat,
    provider: &str,
    model: &str,
) -> Result<SynthesizeResult, ProtocolError> {
    let mut audio = Vec::new();
    while let Some(event) = stream.next().await {
        match event {
            StreamEvent::AudioDelta { data, .. } => audio.extend_from_slice(&data),
            StreamEvent::Error { error, .. } => return Err(error),
            StreamEvent::Done { .. } => break,
            _ => {}
        }
    }
    let voice_usage = stream.take_voice_usage().await;
    if voice_usage
        .as_ref()
        .is_some_and(|usage| usage.outcome == VoiceOutcome::Failed)
    {
        return Err(ProtocolError::new(
            ErrorCode::ProviderStreamError,
            "speech synthesis ended without a completion event",
        )
        .with_provider(provider)
        .with_model(model));
    }
    Ok(SynthesizeResult {
        voice_usage,
        audio: Bytes::from(audio),
        format,
        diagnostic_metadata: serde_json::Value::Null,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchest_protocol::AudioFormat;
    use serde_json::Value;

    fn req(voice: Option<&str>) -> SynthesizeRequest {
        SynthesizeRequest {
            text: "hi".into(),
            voice: voice.map(str::to_string),
            format: AudioFormat::Mp3,
            options: Value::Null,
        }
    }

    #[test]
    fn require_explicit_voice_accepts_non_empty() {
        assert_eq!(
            require_explicit_voice(&req(Some("longxiaochun"))).unwrap(),
            "longxiaochun"
        );
    }

    #[test]
    fn require_explicit_voice_rejects_none_and_empty() {
        for voice in [None, Some("")] {
            let err = require_explicit_voice(&req(voice)).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidRequest);
            assert!(
                err.message.contains("voice"),
                "expected voice-focused message, got {}",
                err.message
            );
        }
    }
}
