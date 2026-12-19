//! Responses SSE framing and typed deltas. Only the terminal snapshot authorizes dispatch.
use crate::{ContentBlock, ModelError, ModelResponse, StopReason, StreamEvent, TokenUsage};
use orchest_provider_core::sse::SseDecoder;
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

fn finish(response: &Value, mut calls: HashMap<usize, Call>) -> Result<ModelResponse, ModelError> {
    let mut content = vec![];
    let mut stop_reason = StopReason::EndTurn;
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
                    text: None,
                    signature: None,
                    provider_details: Some(item.clone()),
                });
            }
            "function_call" => {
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
                stop_reason = StopReason::ToolUse;
            }
            "message" => {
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
    let mut decoder = SseDecoder::new();
    let mut bytes = vec![];
    let mut calls = HashMap::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| invalid())? {
        bytes.extend_from_slice(&chunk);
        // Keep partial UTF-8 codepoints until their full line is available.
        let Some(end) = bytes.iter().rposition(|b| *b == b'\n') else {
            continue;
        };
        let frames = decoder.push(std::str::from_utf8(&bytes[..=end]).map_err(|_| invalid())?);
        bytes.drain(..=end);
        for frame in frames {
            let v: Value = serde_json::from_str(&frame.data).map_err(|_| invalid())?;
            let index = || {
                v["output_index"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(invalid)
            };
            let item = &v["item"];
            let event = match field(&v, "type")? {
                "response.output_text.delta" | "response.refusal.delta" => StreamEvent::Text {
                    delta: field(&v, "delta")?.into(),
                },
                "response.output_item.added" if item["type"] == "function_call" => {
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
                    let call = calls.get_mut(&index()?).ok_or_else(invalid)?;
                    if call.done || call.id != field(item, "call_id")? {
                        return Err(invalid());
                    }
                    call.done = true;
                    StreamEvent::ToolUseEnd {
                        id: call.id.clone(),
                    }
                }
                "response.completed" => return finish(&v["response"], calls),
                "response.failed" | "response.incomplete" | "error" => return Err(invalid()),
                _ => continue,
            };
            if let Some(tx) = tx {
                let _ = tx.send(event).await;
            }
        }
    }
    Err(invalid())
}
