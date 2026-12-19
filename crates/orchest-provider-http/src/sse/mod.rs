//! Server-Sent Events (SSE) stream parser for OpenAI-compatible APIs.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::{ContentBlock, ModelError, StopReason, StreamEvent, TokenUsage, UpstreamErrorDetail};

mod turn;
use turn::{ChatDelta, ChatTurn};

#[derive(Debug)]
pub(crate) struct SseParseResult {
    pub content: Vec<ContentBlock>,
    pub usage: TokenUsage,
    pub stop_reason: StopReason,
    pub first_token_latency: Option<Duration>,
}

#[allow(clippy::too_many_lines)] // justified: SSE state-machine parser, splitting mid-stream logic would reduce readability
pub(crate) async fn parse_openai_sse_stream(
    stream: impl Stream<Item = Result<Bytes, reqwest::Error>>,
    tx: Option<&mpsc::Sender<StreamEvent>>,
    reasoning_field: Option<&str>,
    reasoning_details_field: Option<&str>,
    start: Instant,
) -> Result<SseParseResult, ModelError> {
    tokio::pin!(stream);

    let mut frames = crate::wire::Frames::default();
    let mut turn = ChatTurn::default();
    let mut text = String::new();
    let mut usage = TokenUsage::default();
    let mut got_done = false;
    let mut thinking_text = String::new();
    let mut thinking_active = false;
    let mut thinking_details: Option<Value> = None;
    let mut first_token_latency: Option<Duration> = None;

    while let Some(chunk_result) = stream.next().await {
        let chunk = chunk_result.map_err(|e| ModelError {
            message: e.to_string(),
            code: Some("stream_error".into()),
            provider: None,
            status: None,
            retry_after_secs: None,
            upstream: None,
        })?;

        for frame in frames.push(&chunk)? {
            let data = frame.data.as_str();
            if frame.event.as_deref() == Some("error") {
                return Err(crate::wire::stream_error(
                    &crate::wire::parse_json(data).unwrap_or(Value::Null),
                ));
            }
            if data == "[DONE]" {
                got_done = true;
                break;
            }
            let value: Value = crate::wire::parse_json(data).map_err(|e| ModelError {
                message: format!("malformed SSE JSON: {e}"),
                code: Some("invalid_json".into()),
                provider: None,
                status: None,
                retry_after_secs: None,
                upstream: Some(Arc::new(UpstreamErrorDetail {
                    code: None,
                    message: None,
                    body: Some(Value::String(data.to_string())),
                })),
            })?;

            let parsed = turn.accept(&value)?;
            if let Some(usage_value) = value.get("usage").filter(|u| !u.is_null()) {
                usage.input_tokens = usage_value
                    .get("prompt_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(usage.input_tokens);
                usage.output_tokens = usage_value
                    .get("completion_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(usage.output_tokens);

                if let Some(details) = usage_value.get("prompt_tokens_details") {
                    if let Some(cached) = details.get("cached_tokens").and_then(Value::as_u64) {
                        usage.cache_read_tokens = cached;
                    }
                }
                if let Some(cached) = usage_value
                    .get("prompt_cache_hit_tokens")
                    .and_then(Value::as_u64)
                {
                    usage.cache_read_tokens = cached;
                }
                if let Some(missed) = usage_value
                    .get("prompt_cache_miss_tokens")
                    .and_then(Value::as_u64)
                {
                    usage
                        .details
                        .insert("prompt_cache_miss_tokens".into(), missed);
                }
                if let Some(details) = usage_value.get("completion_tokens_details") {
                    if let Some(rt) = details.get("reasoning_tokens").and_then(Value::as_u64) {
                        usage.reasoning_tokens = rt;
                    }
                }
            }

            let Some(ChatDelta {
                fields: delta,
                tool_events,
            }) = parsed
            else {
                continue;
            };

            if let Some(fragment) = delta["refusal"].as_str() {
                text.push_str(fragment);
                if let Some(tx) = tx {
                    let _ = tx
                        .send(StreamEvent::Text {
                            delta: fragment.into(),
                        })
                        .await;
                }
            }
            // Reasoning/thinking extraction
            if let Some(field_name) = reasoning_field {
                let reasoning_content =
                    delta.get(field_name).and_then(Value::as_str).or_else(|| {
                        if field_name != "reasoning_content" {
                            delta.get("reasoning_content").and_then(Value::as_str)
                        } else {
                            None
                        }
                    });

                if let Some(r_text) = reasoning_content {
                    if !thinking_active {
                        thinking_active = true;
                        if let Some(tx) = tx {
                            let _ = tx.send(StreamEvent::ThinkingStart).await;
                        }
                    }
                    thinking_text.push_str(r_text);
                    if let Some(tx) = tx {
                        let _ = tx
                            .send(StreamEvent::Thinking {
                                delta: r_text.to_string(),
                            })
                            .await;
                    }
                } else if thinking_active {
                    // Reasoning field went away — end thinking
                    thinking_active = false;

                    if let Some(details_field) = reasoning_details_field {
                        if let Some(details) = delta.get(details_field) {
                            thinking_details = Some(details.clone());
                        }
                    }
                    if let Some(tx) = tx {
                        let _ = tx
                            .send(StreamEvent::ThinkingEnd {
                                signature: None,
                                provider_details: thinking_details.clone(),
                            })
                            .await;
                    }
                }

                // Also check for reasoning_details on any delta
                if let Some(details_field) = reasoning_details_field {
                    if let Some(details) = delta.get(details_field) {
                        thinking_details = Some(details.clone());
                    }
                }
            }

            // Text content
            if let Some(content) = delta.get("content").and_then(Value::as_str) {
                if thinking_active {
                    // End thinking before text starts
                    thinking_active = false;
                    if let Some(tx) = tx {
                        let _ = tx
                            .send(StreamEvent::ThinkingEnd {
                                signature: None,
                                provider_details: thinking_details.clone(),
                            })
                            .await;
                    }
                }
                first_token_latency.get_or_insert_with(|| start.elapsed());
                text.push_str(content);
                if let Some(tx) = tx {
                    let _ = tx
                        .send(StreamEvent::Text {
                            delta: content.to_string(),
                        })
                        .await;
                }
            }

            // Tool calls
            for event in tool_events {
                first_token_latency.get_or_insert_with(|| start.elapsed());
                if let Some(tx) = tx {
                    let _ = tx.send(event).await;
                }
            }
        }
        if got_done {
            break;
        }
    }

    // End any still-active thinking
    if thinking_active {
        if let Some(tx) = tx {
            let _ = tx
                .send(StreamEvent::ThinkingEnd {
                    signature: None,
                    provider_details: thinking_details.clone(),
                })
                .await;
        }
    }

    if !got_done {
        return Err(ModelError {
            message: "SSE stream ended without [DONE] signal".into(),
            code: Some("stream_interrupted".into()),
            provider: None,
            status: None,
            retry_after_secs: None,
            upstream: None,
        });
    }

    // Build content blocks
    let mut content = Vec::new();

    if !thinking_text.is_empty() {
        content.push(ContentBlock::Thinking {
            text: Some(thinking_text),
            signature: None,
            provider_details: thinking_details,
        });
    }

    if !text.is_empty() {
        content.push(ContentBlock::Text(text));
    }

    let stop_reason = turn.finish(&mut content)?;
    if let Some(tx) = tx {
        for block in &content {
            if let ContentBlock::ToolUse { id, .. } = block {
                let _ = tx.send(StreamEvent::ToolUseEnd { id: id.clone() }).await;
            }
        }
    }
    Ok(SseParseResult {
        content,
        usage,
        stop_reason,
        first_token_latency,
    })
}

#[cfg(test)]
mod tests;
