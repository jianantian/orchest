//! Server-Sent Events (SSE) stream parser for OpenAI-compatible APIs.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::{ContentBlock, ModelError, StopReason, StreamEvent, TokenUsage, UpstreamErrorDetail};

struct ToolCallAccum {
    id: String,
    name: String,
    args: String,
    started: bool,
}

fn map_stop_reason(raw: &str) -> StopReason {
    match raw {
        "stop" => StopReason::EndTurn,
        "tool_calls" | "function_call" => StopReason::ToolUse,
        "length" => StopReason::MaxTokens,
        "content_filter" => StopReason::ContentFilter,
        other => StopReason::Other(other.to_string()),
    }
}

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
    let mut refused = false;
    let mut text = String::new();
    let mut tool_calls: Vec<ToolCallAccum> = Vec::new();
    let mut usage = TokenUsage::default();
    let mut stop_reason = None;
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
            if data == "[DONE]" {
                got_done = true;
                break;
            }
            let value: Value = serde_json::from_str(data).map_err(|e| ModelError {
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

            if value.get("error").is_some_and(|v| !v.is_null()) {
                return Err(crate::wire::stream_error(&value));
            }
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

            let Some(choice) = value
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|v| v.first())
            else {
                continue;
            };

            if stop_reason.is_some() && !choice["delta"]["tool_calls"].is_null() {
                return Err(crate::wire::invalid_call());
            }
            if let Some(reason) = choice.get("finish_reason").filter(|v| !v.is_null()) {
                let raw = reason.as_str().ok_or_else(crate::wire::invalid_call)?;
                crate::wire::record_stop(&mut stop_reason, map_stop_reason(raw))?;
            }
            let Some(delta) = choice.get("delta") else {
                continue;
            };

            if let Some(fragment) = delta["refusal"].as_str() {
                refused = true;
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
            if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    let idx = call.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                    if idx > tool_calls.len() {
                        return Err(crate::wire::invalid_call());
                    }
                    if tool_calls.len() == idx {
                        tool_calls.push(ToolCallAccum {
                            id: String::new(),
                            name: String::new(),
                            args: String::new(),
                            started: false,
                        });
                    }
                    if let Some(id) = call.get("id").and_then(Value::as_str) {
                        if !tool_calls[idx].id.is_empty() && tool_calls[idx].id != id {
                            return Err(crate::wire::invalid_call());
                        }
                        tool_calls[idx].id = id.to_string();
                    }
                    if let Some(function) = call.get("function") {
                        if let Some(name) = function.get("name").and_then(Value::as_str) {
                            if !tool_calls[idx].name.is_empty() && tool_calls[idx].name != name {
                                return Err(crate::wire::invalid_call());
                            }
                            tool_calls[idx].name = name.to_string();
                        }
                        if let Some(arguments) = function.get("arguments").and_then(Value::as_str) {
                            // Emit ToolUseStart on first chunk
                            if !tool_calls[idx].started {
                                tool_calls[idx].started = true;
                                first_token_latency.get_or_insert_with(|| start.elapsed());
                                if let Some(tx) = tx {
                                    let _ = tx
                                        .send(StreamEvent::ToolUseStart {
                                            id: tool_calls[idx].id.clone(),
                                            name: tool_calls[idx].name.clone(),
                                        })
                                        .await;
                                }
                            }
                            tool_calls[idx].args.push_str(arguments);
                            if let Some(tx) = tx {
                                let _ = tx
                                    .send(StreamEvent::ToolUseArgsChunk {
                                        id: tool_calls[idx].id.clone(),
                                        delta: arguments.to_string(),
                                    })
                                    .await;
                            }
                        }
                    }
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

    for tc in tool_calls {
        let input: Value =
            serde_json::from_str(&tc.args).map_err(|_| crate::wire::invalid_call())?;
        content.push(ContentBlock::ToolUse {
            id: tc.id,
            name: tc.name,
            input,
        });
    }

    let stop_reason = if refused {
        StopReason::Refusal
    } else {
        stop_reason.unwrap_or(StopReason::EndTurn)
    };
    crate::wire::validate_calls(&content, &stop_reason)?;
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
