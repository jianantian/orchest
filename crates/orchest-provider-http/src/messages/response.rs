//! Shared Anthropic-Messages SSE consumer (ADR-0002 Phase 3). Drains a Messages
//! API byte stream (message_start / content_block_delta / thinking_delta /
//! message_stop) into a [`StreamOutcome`], forwarding deltas to an optional event
//! sender. Provider-agnostic: it only needs the byte stream, a provider tag for
//! error attribution, and the sender. Both Anthropic and Minimax speak this exact
//! wire format.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::{json, Value};
use tokio::sync::mpsc;

mod block;

use crate::wire::{event_type, invalid_call, parse_json};
use crate::{ContentBlock, ModelError, StopReason, StreamEvent, TokenUsage, UpstreamErrorDetail};
use block::Block;

pub(crate) fn map_stop_reason(raw: &str) -> StopReason {
    match raw {
        "end_turn" => StopReason::EndTurn,
        "tool_use" => StopReason::ToolUse,
        "max_tokens" => StopReason::MaxTokens,
        "stop_sequence" => StopReason::StopSequence,
        "pause_turn" | "compaction" => StopReason::Pause,
        "refusal" => StopReason::Refusal,
        "model_context_window_exceeded" => StopReason::ContextWindowExceeded,
        other => StopReason::Other(other.to_string()),
    }
}

pub(super) struct StreamOutcome {
    pub content: Vec<ContentBlock>,
    pub usage: TokenUsage,
    pub stop_reason: StopReason,
    pub first_token_latency: Option<Duration>,
}

// Legacy streams may omit message_start or all indices. Once the first
// block selects an indexing convention it is fixed for the whole turn.
enum Phase {
    Fresh,
    Started,
    Open { index: Option<u64>, block: Block },
    Between { next: Option<u64> },
    Stopped(StopReason),
}

fn index(data: &Value) -> Result<Option<u64>, ModelError> {
    data.get("index")
        .map(|v| v.as_u64().ok_or_else(invalid_call))
        .transpose()
}

impl Phase {
    fn start_block(self, data: &Value) -> Result<(Self, Option<StreamEvent>), ModelError> {
        let index = index(data)?;
        match self {
            Self::Fresh | Self::Started if index.unwrap_or_default() == 0 => {}
            Self::Between { next } if next == index => {}
            _ => return Err(invalid_call()),
        }
        let (block, event) = Block::start(&data["content_block"])?;
        Ok((Self::Open { index, block }, event))
    }

    fn stop(self, reason: &Value) -> Result<Self, ModelError> {
        if matches!(self, Self::Open { .. }) {
            return Err(invalid_call());
        }
        if reason.is_null() {
            return Ok(match self {
                Self::Fresh => Self::Started,
                other => other,
            });
        }
        let mut previous = match self {
            Self::Stopped(stop) => Some(stop),
            _ => None,
        };
        crate::wire::record_stop(
            &mut previous,
            map_stop_reason(reason.as_str().ok_or_else(invalid_call)?),
        )?;
        previous.map(Self::Stopped).ok_or_else(invalid_call)
    }
}

/// Drains an Anthropic Messages API SSE byte stream, forwarding deltas to
/// `tx` as they arrive (if present) and accumulating the final content
/// blocks / usage / stop reason for the non-streaming `ModelResponse`.
pub(super) async fn consume_event_stream(
    mut stream: impl Stream<Item = reqwest::Result<Bytes>> + Unpin,
    provider: &str,
    tx: Option<&mpsc::Sender<StreamEvent>>,
    start: Instant,
) -> Result<StreamOutcome, ModelError> {
    let mut frames = crate::wire::Frames::default();
    let mut phase = Phase::Fresh;
    let mut content_blocks: Vec<ContentBlock> = Vec::new();
    let mut usage = TokenUsage::default();

    let mut first_token_latency: Option<Duration> = None;

    while let Some(chunk_result) = stream.next().await {
        let chunk = chunk_result.map_err(|e| {
            if e.is_timeout() {
                crate::failure::transport(e)
            } else {
                ModelError {
                    message: e.to_string(),
                    code: Some("stream_error".into()),
                    provider: Some(provider.into()),
                    status: None,
                    retry_after_secs: None,
                    upstream: None,
                }
            }
        })?;
        for frame in frames.push(&chunk)? {
            let event_data = frame.data;
            let data: Value = parse_json(&event_data).map_err(|e| ModelError {
                message: format!("malformed SSE JSON: {e}"),
                code: Some("invalid_json".into()),
                provider: Some(provider.into()),
                status: None,
                retry_after_secs: None,
                upstream: Some(Arc::new(UpstreamErrorDetail {
                    code: None,
                    message: None,
                    body: Some(json!(event_data)),
                })),
            })?;

            let kind = event_type(frame.event.as_deref(), &data)?;
            if kind == "error" || !data["error"].is_null() {
                return Err(crate::wire::stream_error(&data));
            }
            // A reason outside message_delta cannot authorize or override a turn.
            if !data["stop_reason"].is_null()
                || !data["message"]["stop_reason"].is_null()
                || (kind != "message_delta" && !data["delta"]["stop_reason"].is_null())
            {
                return Err(invalid_call());
            }
            let event = match kind {
                "content_block_start" => {
                    let (next, event) = phase.start_block(&data)?;
                    phase = next;
                    event
                }
                "content_block_delta" => {
                    let Phase::Open {
                        index: active,
                        ref mut block,
                    } = phase
                    else {
                        return Err(invalid_call());
                    };
                    if active != index(&data)? {
                        return Err(invalid_call());
                    }
                    let event = block.delta(&data["delta"])?;
                    if matches!(
                        event,
                        Some(StreamEvent::Text { .. } | StreamEvent::ToolUseArgsChunk { .. })
                    ) {
                        first_token_latency.get_or_insert_with(|| start.elapsed());
                    }
                    event
                }
                "content_block_stop" => {
                    let Phase::Open {
                        index: active,
                        block,
                    } = phase
                    else {
                        return Err(invalid_call());
                    };
                    if active != index(&data)? {
                        return Err(invalid_call());
                    }
                    phase = Phase::Between {
                        next: active.map(|n| n + 1),
                    };
                    block.finish(data.get("content_block"), &mut content_blocks)?
                }
                "message_delta" => {
                    phase = phase.stop(&data["delta"]["stop_reason"])?;
                    if let Some(n) = data["usage"]["output_tokens"].as_u64() {
                        usage.output_tokens = n;
                    }
                    None
                }
                "message_start" => {
                    let msg = &data["message"];
                    if !matches!(phase, Phase::Fresh)
                        || !msg.is_object()
                        || msg
                            .get("content")
                            .is_some_and(|v| !matches!(v.as_array(), Some(a) if a.is_empty()))
                    {
                        return Err(invalid_call());
                    }
                    phase = Phase::Started;
                    let u = &msg["usage"];
                    usage.input_tokens = u["input_tokens"].as_u64().unwrap_or_default();
                    usage.cache_read_tokens =
                        u["cache_read_input_tokens"].as_u64().unwrap_or_default();
                    usage.cache_write_tokens = u["cache_creation_input_tokens"]
                        .as_u64()
                        .unwrap_or_default();
                    None
                }
                "message_stop" => {
                    let stop_reason = match phase {
                        Phase::Open { .. } => return Err(invalid_call()),
                        Phase::Stopped(stop) => stop,
                        _ => StopReason::EndTurn,
                    };
                    crate::wire::validate_calls(&content_blocks, &stop_reason)?;
                    return Ok(StreamOutcome {
                        content: content_blocks,
                        usage,
                        stop_reason,
                        first_token_latency,
                    });
                }
                _ => None,
            };
            if let (Some(tx), Some(event)) = (tx, event) {
                let _ = tx.send(event).await;
            }
        }
    }
    Err(ModelError {
        message: "SSE stream ended without message_stop".into(),
        code: Some("stream_interrupted".into()),
        provider: Some(provider.into()),
        status: None,
        retry_after_secs: None,
        upstream: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_indexing_is_consistent_across_the_turn() {
        let mut data = json!({"content_block":{"type":"text"}});
        assert!(Phase::Between { next: Some(1) }.start_block(&data).is_err());
        for bad in [json!(0), json!(2), json!(-1), json!("1"), Value::Null] {
            data["index"] = bad;
            assert!(Phase::Between { next: Some(1) }.start_block(&data).is_err());
        }
        data["index"] = json!(1);
        assert!(Phase::Fresh.start_block(&data).is_err());
        assert!(Phase::Between { next: None }.start_block(&data).is_err());
        assert!(Phase::Between { next: Some(1) }.start_block(&data).is_ok());
    }

    #[test]
    fn stop_snapshot_cannot_replace_any_part_of_a_call() {
        let start = json!({"type":"tool_use","id":"c1","name":"lookup","input":{}});
        for field in [
            json!({"type":"text"}),
            json!({"id":"c2"}),
            json!({"name":"delete"}),
            json!({"input":{}}),
            json!({"input":{"n":1}}),
        ] {
            let (mut block, _) = Block::start(&start).unwrap();
            block
                .delta(&json!({"type":"input_json_delta","partial_json":r#"{"n":1}"#}))
                .unwrap();
            let mut content = Vec::new();
            let result = block.finish(Some(&field), &mut content);
            assert_eq!(result.is_ok(), field == json!({"input":{"n":1}}));
            assert_eq!(result.is_err(), content.is_empty());
        }
    }

    #[tokio::test]
    async fn incomplete_input_never_becomes_an_empty_object() {
        for args in [None, Some(""), Some("{"), Some("[]"), Some("{}")] {
            let mut events = vec![
                json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"1","name":"lookup","input":{}}}),
            ];
            if let Some(partial) = args {
                events.push(json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":partial}}));
            }
            events.extend([
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
                json!({"type":"message_stop"}),
            ]);
            let stream = futures_util::stream::iter(
                events
                    .into_iter()
                    .map(|v| Ok(Bytes::from(format!("data:{v}\r\n\r\n")))),
            );
            let result = consume_event_stream(stream, "fixture", None, Instant::now()).await;
            assert_eq!(result.is_ok(), matches!(args, None | Some("{}")));
        }
    }
}
