//! Unified streaming event model for incremental responses across capabilities.
//!
//! One **delta-granular content-event core** (`StreamEvent`, extended in place so
//! the existing push-based `ModelAdapter` keeps compiling) carries text/thinking/
//! tool-use deltas plus the duplex/asr/tts additions (`AudioDelta`, `Transcript`,
//! `Content`, `Lifecycle`, `Error`). Routing/control concerns ride in
//! [`LifecycleEvent`]; modality-specific detail with no core meaning rides in
//! [`CapabilityEventExt`]. Designed in
//! `docs/archive/iteration/v0_9_12/issues/001-protocol-design/design.md` §1.

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::error::ProtocolError;
use crate::response::TokenUsage;
use crate::types::ContentBlock;

// ---------------------------------------------------------------------------
// Supporting content-shape types (lifted into the spine for the event model)
// ---------------------------------------------------------------------------

/// Audio encoding for [`StreamEvent::AudioDelta`]. Superset of the asr/tts
/// per-crate `AudioFormat`s; those converge onto this in Issue 006.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AudioFormat {
    Pcm,
    Pcm16Le,
    Wav,
    WavPcm16Le,
    Opus,
    OggOpus,
    Mp3,
    M4a,
    Aac,
    Ogg,
    Flac,
}

/// Whether a transcript fragment is still revisable or finalized.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TranscriptStability {
    Provisional,
    Committed,
}

/// Whether a transcript update replaces the segment or appends to it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TranscriptUpdateKind {
    Snapshot,
    Append,
}

/// Identifies which transcript segment an event refers to.
///
/// Cross-dialect contract (ADR-0006 D2, D3):
///
/// - **Draft** — the `Provisional` updates of one segment are always
///   [`TranscriptUpdateKind::Snapshot`]: each carries the segment's full current
///   text and replaces the previous one.
/// - **Stable** — a `Committed` update is either [`TranscriptUpdateKind::Append`]
///   (appends to the segment's confirmed text) or
///   [`TranscriptUpdateKind::Snapshot`] (the segment's confirmed text is exactly
///   this). Both are legal; which one a model produces is declared by the
///   dialect (and, from voice V2 on, by the capability catalog). Once a segment
///   has a Stable, no further Draft arrives for that `segment_id`.
///
/// Segment ids are derived from each provider's native protocol (utterance
/// start times, sentence begin times, …) or synthesized by the dialect mapper
/// when the wire carries no segment identity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SegmentRef {
    pub segment_id: Option<String>,
    pub update_kind: TranscriptUpdateKind,
}

/// Routing / session / control signals — capability-neutral, **not** content.
/// Subsumes asr `RouteSelected`/`Started`/`EndOfSpeech`, tts `RouteSelected`/
/// `Started`, and the realtime transport lifecycle.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "lifecycle", rename_all = "snake_case")]
#[non_exhaustive]
pub enum LifecycleEvent {
    RouteSelected {
        provider: String,
        model: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trace_id: Option<String>,
    },
    SessionStarted {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
    },
    /// A Turn: the speaker finished one round of speech, so the application
    /// may hand the confirmed text to the business logic or an agent
    /// (ADR-0006 D2). It is not the same as "more text was committed".
    ///
    /// `segment` carries the `segment_id` of the Stable this Turn ends
    /// (ADR-0006 D7.1). It is `None` only when no Stable is pending, e.g. a
    /// Finalize that found nothing to finalize. Dialects without a native Turn
    /// signal synthesize one after the Stable is committed (ADR-0006 D6).
    EndOfSpeech {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        segment: Option<SegmentRef>,
    },
    /// Client- or server-initiated barge-in.
    Interrupted,
    SessionClosed,
}

/// Typed, **closed** per-capability extension — the escape hatch for modality
/// detail with no core analogue (e.g. ASR endpointing). One variant per
/// capability that genuinely needs it; not a god-payload.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "capability", rename_all = "snake_case")]
#[non_exhaustive]
pub enum CapabilityEventExt {
    /// ASR-specific detail (segment/endpointing/diagnostics) the rich
    /// `AsrModelCapabilities`-class events fold into during Issue 006.
    Asr(Value),
}

// ---------------------------------------------------------------------------
// The unified streaming event
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[non_exhaustive]
pub enum StreamEvent {
    // --- text / thinking (unchanged delta granularity) ---
    Text {
        delta: String,
    },
    ThinkingStart,
    Thinking {
        delta: String,
    },
    ThinkingEnd {
        signature: Option<String>,
        provider_details: Option<Value>,
    },

    // --- tool use (unchanged delta granularity — load-bearing for omni) ---
    ToolUseStart {
        id: String,
        name: String,
    },
    ToolUseArgsChunk {
        id: String,
        delta: String,
    },
    ToolUseEnd {
        id: String,
    },

    // --- audio output (duplex / tts) ---
    AudioDelta {
        data: Bytes,
        format: AudioFormat,
        sequence: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tts: Option<crate::TtsAudioContext>,
    },

    Tts(crate::TtsEvent),
    /// Final native word spans relative to the start of the indicated AudioDelta.
    TtsWords {
        context_id: u64,
        flush_id: Option<u64>,
        audio_start_sequence: u64,
        words: Vec<crate::TtsWord>,
    },

    // --- transcript (asr / omni) ---
    /// A transcript fragment. `segment` identifies the sentence/segment this
    /// update refers to — see [`SegmentRef`] for the cross-dialect
    /// snapshot/append contract.
    Transcript {
        text: String,
        stability: TranscriptStability,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        segment: Option<SegmentRef>,
    },

    // --- a full content block emitted mid-stream (Chameleon: turn emits Image) ---
    //     reuses the content model, not a provider-local struct
    Content {
        block: ContentBlock,
    },

    // --- routing / session / control ---
    Lifecycle(LifecycleEvent),

    // --- in-band error (non-fatal or fatal) ---
    Error {
        error: ProtocolError,
        fatal: bool,
    },

    // --- typed per-capability extension ---
    Extension(CapabilityEventExt),

    // --- terminal ---
    Done {
        usage: TokenUsage,
    },
}

// ---------------------------------------------------------------------------
// Pulled delivery (the target for asr/tts/realtime; chat converges in Issue 005)
// ---------------------------------------------------------------------------

/// A pulled stream of [`StreamEvent`]s. Generalizes the existing
/// `AsrEventStream`/`TtsEventStream` so every pull-side capability speaks one
/// receiver type. New traits (`RealtimeSession`) expose this; the push-based
/// `ModelAdapter` keeps its `mpsc::Sender<StreamEvent>` until Issue 005.
#[derive(Debug)]
pub struct EventStream {
    inner: mpsc::Receiver<StreamEvent>,
    cancellation: Option<StreamCancellation>,
    voice_usage: Option<tokio::sync::oneshot::Receiver<crate::VoiceUsage>>,
}

/// Independent of the audio queue. Clones signal the same session.
#[derive(Debug, Default, Clone)]
pub struct StreamCancellation(std::sync::Arc<tokio::sync::Notify>);

impl StreamCancellation {
    /// Stop the producer without waiting for it to drain audio.
    pub fn cancel(&self) {
        self.0.notify_one();
    }

    /// For the single producer supervising this stream.
    #[doc(hidden)]
    pub async fn cancelled(&self) {
        self.0.notified().await;
    }
}

impl EventStream {
    #[doc(hidden)]
    #[must_use]
    pub fn with_cancellation(mut self, cancellation: StreamCancellation) -> Self {
        self.cancellation = Some(cancellation);
        self
    }

    /// Built-in ASR streams offer cancellation even while waiting for the last result.
    pub fn cancellation_handle(&self) -> Option<StreamCancellation> {
        self.cancellation.clone()
    }

    pub fn new(inner: mpsc::Receiver<StreamEvent>) -> Self {
        Self {
            inner,
            voice_usage: None,
            cancellation: None,
        }
    }

    /// Build a connected sink/stream pair for an in-process producer.
    pub fn channel(capacity: usize) -> (mpsc::Sender<StreamEvent>, Self) {
        let (tx, rx) = mpsc::channel(capacity);
        (tx, Self::new(rx))
    }

    /// Attach a producer's one-time speech settlement to the stream.
    #[must_use]
    pub fn with_voice_usage(
        mut self,
        receiver: tokio::sync::oneshot::Receiver<crate::VoiceUsage>,
    ) -> Self {
        self.voice_usage = Some(receiver);
        self
    }

    /// Read speech usage once after the terminal event or EOF.
    /// Drain the events first so the producer can finish under backpressure.
    pub async fn take_voice_usage(&mut self) -> Option<crate::VoiceUsage> {
        let result = self.voice_usage.as_mut()?.await.ok();
        self.voice_usage = None;
        result
    }

    /// Number of events currently queued for this consumer.
    pub fn queued_events(&self) -> usize {
        self.inner.len()
    }

    /// Pull the next event, or `None` when the producer is done.
    pub async fn next(&mut self) -> Option<StreamEvent> {
        self.inner.recv().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::MediaSource;

    #[test]
    fn mobile_audio_formats_use_stable_wire_names() {
        assert_eq!(serde_json::to_value(AudioFormat::M4a).unwrap(), "m4a");
        assert_eq!(serde_json::to_value(AudioFormat::Aac).unwrap(), "aac");
    }

    /// The **Chameleon ruler** (Issue 007 acceptance): a chat turn that produces an
    /// image emits a full `Image` content block **in its own `StreamEvent` stream**
    /// — the same channel that carries its text — so it needs no `GenTask`
    /// submit/poll/fetch job. This pins the design that a multimodal `ChatModel`'s
    /// image output rides the content model, not the gen tier.
    #[tokio::test]
    async fn chameleon_chat_stream_emits_image_without_gentask() {
        let (tx, mut events) = EventStream::channel(8);

        // One chat turn: a text delta, then a full Image content block, over the
        // single ChatModel output channel.
        tx.send(StreamEvent::Text {
            delta: "here is the picture you asked for: ".to_string(),
        })
        .await
        .unwrap();
        tx.send(StreamEvent::Content {
            block: ContentBlock::Image {
                source: MediaSource::Url {
                    url: "https://example/cat.png".to_string(),
                },
                detail: None,
            },
        })
        .await
        .unwrap();
        drop(tx);

        let mut saw_text = false;
        let mut image_url = None;
        while let Some(event) = events.next().await {
            match event {
                StreamEvent::Text { .. } => saw_text = true,
                StreamEvent::Content {
                    block:
                        ContentBlock::Image {
                            source: MediaSource::Url { url },
                            ..
                        },
                } => {
                    image_url = Some(url);
                }
                _ => {}
            }
        }

        assert!(saw_text, "the same stream carried the turn's text");
        assert_eq!(
            image_url.as_deref(),
            Some("https://example/cat.png"),
            "the chat stream emitted the Image block itself — no GenTask involved",
        );
    }
}
