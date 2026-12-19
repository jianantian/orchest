//! One Chat Completions response carries one choice with indexed function calls.
use crate::wire::{invalid_call, parse_json, record_stop, stream_error};
use crate::{ContentBlock, ModelError, StopReason, StreamEvent};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct ChatTurn {
    id: String,
    model: String,
    stop: Option<StopReason>,
    refused: bool,
    calls: Vec<FunctionCall>,
}

#[derive(Default)]
struct FunctionCall {
    id: String,
    name: String,
    arguments: String,
    started: bool,
}

// Compatible streams may omit identity fields. Once supplied they are immutable.
fn bind(current: &mut String, field: Option<&Value>) -> Result<(), ModelError> {
    if let Some(value) = field {
        let next = value.as_str().ok_or_else(invalid_call)?;
        if next.trim().is_empty() || (!current.is_empty() && current.as_str() != next) {
            return Err(invalid_call());
        }
        if current.is_empty() {
            current.push_str(next);
        }
    }
    Ok(())
}

pub(super) struct ChatDelta<'a> {
    pub fields: &'a Value,
    pub tool_events: Vec<StreamEvent>,
}

impl ChatTurn {
    pub(super) fn accept<'a>(
        &mut self,
        frame: &'a Value,
    ) -> Result<Option<ChatDelta<'a>>, ModelError> {
        if frame["type"] == "error" || !frame["error"].is_null() {
            return Err(stream_error(frame));
        }
        bind(&mut self.id, frame.get("id"))?;
        bind(&mut self.model, frame.get("model"))?;
        if frame
            .get("object")
            .is_some_and(|v| v != "chat.completion.chunk")
        {
            return Err(invalid_call());
        }
        // Usage can arrive in a separate frame after the choice has finished.
        let choices = match frame.get("choices") {
            None if frame["usage"].is_object() => return Ok(None),
            Some(Value::Array(choices)) => choices,
            _ => return Err(invalid_call()),
        };
        let choice = match choices.as_slice() {
            [] => return Ok(None),
            [choice] if choice.is_object() => choice,
            _ => return Err(invalid_call()),
        };
        if choice.get("index").is_some_and(|v| v.as_u64() != Some(0))
            || !choice["message"].is_null()
            || !choice["error"].is_null()
        {
            return Err(invalid_call());
        }
        let delta = choice.get("delta").filter(|v| !v.is_null());
        let delta = if let Some(value) = delta {
            let fields = value.as_object().ok_or_else(invalid_call)?;
            if (self.stop.is_some() && !fields.is_empty())
                || (!value["role"].is_null() && value["role"] != "assistant")
                || !value["function_call"].is_null()
                || !value["error"].is_null()
                || (!value["content"].is_null() && !value["content"].is_string())
                || (!value["refusal"].is_null() && !value["refusal"].is_string())
            {
                return Err(invalid_call());
            }
            self.refused |= !value["refusal"].is_null();
            let tool_events = match &value["tool_calls"] {
                Value::Null => Vec::new(),
                Value::Array(calls) => self.append_calls(calls)?,
                _ => return Err(invalid_call()),
            };
            Some(ChatDelta {
                fields: value,
                tool_events,
            })
        } else {
            None
        };
        // The final choice can carry the last argument fragment and finish together.
        if !choice["finish_reason"].is_null() {
            let raw = choice["finish_reason"].as_str().ok_or_else(invalid_call)?;
            let reason = match raw {
                "stop" => StopReason::EndTurn,
                "tool_calls" => StopReason::ToolUse,
                // The deprecated function_call has no tool ID for continuation.
                "function_call" => return Err(invalid_call()),
                "length" => StopReason::MaxTokens,
                "content_filter" => StopReason::ContentFilter,
                other => StopReason::Other(other.to_string()),
            };
            record_stop(&mut self.stop, reason)?;
        }
        Ok(delta)
    }

    fn append_calls(&mut self, calls: &[Value]) -> Result<Vec<StreamEvent>, ModelError> {
        let mut seen = HashSet::new();
        let mut events = Vec::new();
        for call in calls {
            let index = call["index"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(invalid_call)?;
            if !seen.insert(index)
                || call.get("type").is_some_and(|v| v != "function")
                || !call["custom"].is_null()
            {
                return Err(invalid_call());
            }
            if index == self.calls.len() {
                self.calls.push(FunctionCall::default());
            }
            let slot = self.calls.get_mut(index).ok_or_else(invalid_call)?;
            bind(&mut slot.id, call.get("id"))?;
            let Some(function) = call.get("function") else {
                continue;
            };
            let fields = function.as_object().ok_or_else(invalid_call)?;
            bind(&mut slot.name, fields.get("name"))?;
            if let Some(value) = fields.get("arguments") {
                let fragment = value.as_str().ok_or_else(invalid_call)?;
                if !slot.started {
                    if slot.id.is_empty() || slot.name.is_empty() {
                        return Err(invalid_call());
                    }
                    slot.started = true;
                    events.push(StreamEvent::ToolUseStart {
                        id: slot.id.clone(),
                        name: slot.name.clone(),
                    });
                }
                slot.arguments.push_str(fragment);
                events.push(StreamEvent::ToolUseArgsChunk {
                    id: slot.id.clone(),
                    delta: fragment.into(),
                });
            }
        }
        Ok(events)
    }

    pub(super) fn finish(self, content: &mut Vec<ContentBlock>) -> Result<StopReason, ModelError> {
        for call in self.calls {
            content.push(ContentBlock::ToolUse {
                id: call.id,
                name: call.name,
                input: parse_json(&call.arguments).map_err(|_| invalid_call())?,
            });
        }
        let reason = if self.refused {
            StopReason::Refusal
        } else {
            self.stop.unwrap_or(StopReason::EndTurn)
        };
        crate::wire::validate_calls(content, &reason)?;
        Ok(reason)
    }
}
