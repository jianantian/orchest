//! Responses SSE framing and typed deltas. Only the terminal snapshot authorizes dispatch.
use crate::{ContentBlock, ModelError, ModelResponse, StopReason, StreamEvent, TokenUsage};

use serde_json::Value;
use tokio::sync::mpsc::Sender;
use turn::Turn;

mod turn;

fn invalid() -> ModelError {
    ModelError::internal("Invalid or incomplete Responses stream", "stream_error")
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str, ModelError> {
    v[k].as_str().ok_or_else(invalid)
}

fn index(v: &Value) -> Result<usize, ModelError> {
    v["output_index"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(invalid)
}

// Some compatible endpoints omit status. An explicit unfinished state
// on either snapshot cannot be superseded by response.completed.
fn require_completed(item: &Value) -> Result<(), ModelError> {
    if item
        .get("status")
        .is_some_and(|status| status != "completed")
    {
        return Err(invalid());
    }
    Ok(())
}

fn signals_refusal(kind: &str, event: &Value) -> bool {
    match kind {
        "response.refusal.delta" | "response.refusal.done" => true,
        "response.content_part.added" | "response.content_part.done" => {
            event["part"]["type"] == "refusal"
        }
        "response.output_item.added" | "response.output_item.done" => event["item"]["content"]
            .as_array()
            .is_some_and(|parts| parts.iter().any(|part| part["type"] == "refusal")),
        _ => false,
    }
}

fn finish(response: &Value, mut turn: Turn, refused: bool) -> Result<ModelResponse, ModelError> {
    require_completed(response)?;
    let mut content = vec![];
    let mut stop_reason = if refused {
        StopReason::Refusal
    } else {
        StopReason::EndTurn
    };
    let output = response["output"].as_array().ok_or_else(invalid)?;
    for (index, item) in output.iter().enumerate() {
        let phase = turn.reconcile(index, item)?;
        match field(item, "type")? {
            "reasoning" => {
                field(item, "encrypted_content")?;
                content.push(ContentBlock::Thinking {
                    text: item["summary"]
                        .as_array()
                        .map(|parts| {
                            parts
                                .iter()
                                .filter_map(|p| p["text"].as_str())
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .filter(|s| !s.is_empty()),
                    signature: None,
                    provider_details: Some(item.clone()),
                });
            }
            "function_call" => {
                content.push(turn.tool_use(index, item)?);
                if stop_reason == StopReason::Refusal {
                    return Err(invalid());
                }
                stop_reason = StopReason::ToolUse;
            }
            "message" => {
                for part in item["content"].as_array().ok_or_else(invalid)? {
                    if let Some(phase) = phase.as_deref() {
                        content.push(ContentBlock::AssistantPhase(phase.into()));
                    }
                    match field(part, "type")? {
                        "output_text" => {
                            content.push(ContentBlock::Text(field(part, "text")?.into()))
                        }
                        "refusal" => {
                            stop_reason = StopReason::Refusal;
                            content.push(ContentBlock::Text(field(part, "refusal")?.into()));
                        }
                        _ => return Err(invalid()),
                    }
                }
            }
            _ => return Err(invalid()),
        }
    }
    if turn.len() != output.len() {
        return Err(invalid());
    }
    crate::wire::validate_calls(&content, &stop_reason)?;
    let u = &response["usage"];
    let usage = TokenUsage {
        input_tokens: u["input_tokens"].as_u64().ok_or_else(invalid)?,
        output_tokens: u["output_tokens"].as_u64().ok_or_else(invalid)?,
        reasoning_tokens: u["output_tokens_details"]["reasoning_tokens"]
            .as_u64()
            .unwrap_or_default(),
        cache_read_tokens: u["input_tokens_details"]["cached_tokens"]
            .as_u64()
            .unwrap_or_default(),
        ..Default::default()
    };
    Ok(ModelResponse {
        content,
        usage,
        stop_reason,
        option_adjustments: vec![],
    })
}

pub(super) async fn parse(
    mut response: reqwest::Response,
    tx: Option<&Sender<StreamEvent>>,
) -> Result<ModelResponse, ModelError> {
    let mut refused = false;
    let mut summaries = std::collections::HashSet::new();
    let mut decoder = crate::wire::Frames::default();
    let mut turn = Turn::default();
    while let Some(chunk) = response.chunk().await.map_err(|e| {
        if e.is_timeout() {
            crate::failure::transport(e)
        } else {
            invalid()
        }
    })? {
        for frame in decoder.push(&chunk)? {
            let v = crate::wire::parse_json(&frame.data).map_err(|_| invalid())?;
            let kind = crate::wire::event_type(frame.event.as_deref(), &v)?;
            match kind {
                "response.failed" | "response.incomplete" => {
                    return Err(crate::wire::response_error(&v))
                }
                "error" => return Err(crate::wire::stream_error(&v)),
                _ => turn.observe(kind, &v)?,
            }
            let item = &v["item"];
            refused |= signals_refusal(kind, &v);
            let event = match kind {
                "response.output_text.delta" | "response.refusal.delta" => StreamEvent::Text {
                    delta: field(&v, "delta")?.into(),
                },
                "response.output_item.added" if item["type"] == "function_call" => {
                    turn.start(index(&v)?, item)?
                }
                "response.reasoning_summary_text.delta" => {
                    let key = (index(&v)?, v["summary_index"].as_u64().ok_or_else(invalid)?);
                    if summaries.insert(key) {
                        if let Some(tx) = tx {
                            let _ = tx.send(StreamEvent::ThinkingStart).await;
                        }
                    }
                    StreamEvent::Thinking {
                        delta: field(&v, "delta")?.into(),
                    }
                }
                "response.reasoning_summary_text.done" => {
                    let key = (index(&v)?, v["summary_index"].as_u64().ok_or_else(invalid)?);
                    if !summaries.remove(&key) {
                        continue;
                    }
                    StreamEvent::ThinkingEnd {
                        signature: None,
                        provider_details: None,
                    }
                }
                "response.function_call_arguments.done"
                | "response.function_call_arguments.delta" => {
                    let Some(event) = turn.arguments(
                        index(&v)?,
                        &v,
                        kind == "response.function_call_arguments.done",
                    )?
                    else {
                        continue;
                    };
                    event
                }
                "response.output_item.done" if item["type"] == "function_call" => {
                    turn.end(index(&v)?, item)?
                }
                "response.completed" => {
                    let response = finish(&v["response"], turn, refused)?;
                    if let Some(tx) = tx {
                        for _ in summaries {
                            let _ = tx
                                .send(StreamEvent::ThinkingEnd {
                                    signature: None,
                                    provider_details: None,
                                })
                                .await;
                        }
                    }
                    return Ok(response);
                }
                _ => continue,
            };
            if let Some(tx) = tx {
                let _ = tx.send(event).await;
            }
        }
    }
    Err(invalid())
}
