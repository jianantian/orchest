//! Responses SSE framing and typed deltas. Only the terminal snapshot authorizes dispatch.
use crate::{ContentBlock, ModelError, ModelResponse, StopReason, StreamEvent, TokenUsage};

use serde_json::Value;
use std::collections::HashMap;
use tokio::sync::mpsc::Sender;

fn invalid() -> ModelError {
    ModelError::internal("Invalid or incomplete Responses stream", "stream_error")
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str, ModelError> {
    v[k].as_str().ok_or_else(invalid)
}

struct Call {
    id: String,
    name: String,
    arguments: String,
    done: bool,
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

fn finish(
    response: &Value,
    mut calls: HashMap<usize, Call>,
    refused: bool,
) -> Result<ModelResponse, ModelError> {
    require_completed(response)?;
    let mut content = vec![];
    let mut stop_reason = if refused {
        StopReason::Refusal
    } else {
        StopReason::EndTurn
    };
    for (index, item) in response["output"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .enumerate()
    {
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
                require_completed(item)?;
                let call = calls.remove(&index).ok_or_else(invalid)?;
                if !call.done
                    || call.id != field(item, "call_id")?
                    || call.name != field(item, "name")?
                    || call.arguments != field(item, "arguments")?
                {
                    return Err(invalid());
                }
                let input: Value =
                    serde_json::from_str(field(item, "arguments")?).map_err(|_| invalid())?;
                if !input.is_object() {
                    return Err(invalid());
                }
                content.push(ContentBlock::ToolUse {
                    id: field(item, "call_id")?.into(),
                    name: field(item, "name")?.into(),
                    input,
                });
                if stop_reason == StopReason::Refusal {
                    return Err(invalid());
                }
                stop_reason = StopReason::ToolUse;
            }
            "message" => {
                if let Some(phase) = item["phase"].as_str() {
                    content.push(ContentBlock::AssistantPhase(phase.into()));
                }
                for part in item["content"].as_array().ok_or_else(invalid)? {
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
    if !calls.is_empty() {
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
    let mut calls = HashMap::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| invalid())? {
        for frame in decoder.push(&chunk)? {
            let v: Value = serde_json::from_str(&frame.data).map_err(|_| invalid())?;
            let index = || {
                v["output_index"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(invalid)
            };
            let item = &v["item"];
            let kind = field(&v, "type")?;
            refused |= signals_refusal(kind, &v);
            let event = match kind {
                "response.output_text.delta" | "response.refusal.delta" => StreamEvent::Text {
                    delta: field(&v, "delta")?.into(),
                },
                "response.output_item.added" if item["type"] == "function_call" => {
                    if item["status"] != "in_progress" {
                        require_completed(item)?;
                    }
                    let id = field(item, "call_id")?.to_owned();
                    let name = field(item, "name")?.to_owned();
                    let call = Call {
                        id: id.clone(),
                        name: name.clone(),
                        arguments: String::new(),
                        done: false,
                    };
                    if calls.values().any(|c: &Call| c.id == id)
                        || calls.insert(index()?, call).is_some()
                    {
                        return Err(invalid());
                    }
                    StreamEvent::ToolUseStart { id, name }
                }
                "response.reasoning_summary_text.delta" => {
                    let key = (index()?, v["summary_index"].as_u64().ok_or_else(invalid)?);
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
                    let key = (index()?, v["summary_index"].as_u64().ok_or_else(invalid)?);
                    if !summaries.remove(&key) {
                        continue;
                    }
                    StreamEvent::ThinkingEnd {
                        signature: None,
                        provider_details: None,
                    }
                }
                "response.function_call_arguments.done" => {
                    let call = calls
                        .get(&index()?)
                        .filter(|c| !c.done)
                        .ok_or_else(invalid)?;
                    if field(&v, "arguments")? != call.arguments {
                        return Err(invalid());
                    }
                    continue;
                }
                "response.function_call_arguments.delta" => {
                    let call = calls
                        .get_mut(&index()?)
                        .filter(|c| !c.done)
                        .ok_or_else(invalid)?;
                    let delta = field(&v, "delta")?;
                    call.arguments.push_str(delta);
                    StreamEvent::ToolUseArgsChunk {
                        id: call.id.clone(),
                        delta: delta.into(),
                    }
                }
                "response.output_item.done" if item["type"] == "function_call" => {
                    require_completed(item)?;
                    let call = calls.get_mut(&index()?).ok_or_else(invalid)?;
                    if call.done
                        || call.id != field(item, "call_id")?
                        || item
                            .get("arguments")
                            .is_some_and(|args| args != &call.arguments)
                        || item.get("name").is_some_and(|name| name != &call.name)
                    {
                        return Err(invalid());
                    }
                    call.done = true;
                    StreamEvent::ToolUseEnd {
                        id: call.id.clone(),
                    }
                }
                "response.completed" => {
                    let response = finish(&v["response"], calls, refused)?;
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
                "response.failed" | "response.incomplete" => {
                    return Err(crate::wire::response_error(&v))
                }
                "error" => return Err(crate::wire::stream_error(&v)),
                _ => continue,
            };
            if let Some(tx) = tx {
                let _ = tx.send(event).await;
            }
        }
    }
    Err(invalid())
}
