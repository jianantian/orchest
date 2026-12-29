//! A block owns its deltas until a matching stop consumes it.
use crate::wire::{invalid_call, parse_json};
use crate::{ContentBlock, ModelError, StreamEvent};
use serde_json::{json, Value};

pub(super) enum Block {
    Text(String),
    Thinking {
        text: String,
        signature: String,
    },
    Redacted(String),
    Tool {
        id: String,
        name: String,
        input: Input,
    },
    // Unhandled provider blocks must never become local calls.
    Other(String),
}

pub(super) enum Input {
    Start(Option<Value>),
    Fragments(String),
}

fn string<'a>(data: &'a Value, key: &str) -> Result<&'a str, ModelError> {
    data[key].as_str().ok_or_else(invalid_call)
}

fn initial(data: &Value, key: &str) -> Result<String, ModelError> {
    match data.get(key) {
        None => Ok(String::new()),
        Some(_) => string(data, key).map(str::to_owned),
    }
}

fn check(data: &Value, key: &str, expected: &str) -> Result<(), ModelError> {
    if data.get(key).is_some_and(|v| v != expected) {
        return Err(invalid_call());
    }
    Ok(())
}

impl Block {
    pub(super) fn start(data: &Value) -> Result<(Self, Option<StreamEvent>), ModelError> {
        let mut event = None;
        let block = match string(data, "type")? {
            "text" => Self::Text(initial(data, "text")?),
            "thinking" => {
                event = Some(StreamEvent::ThinkingStart);
                Self::Thinking {
                    text: initial(data, "thinking")?,
                    signature: initial(data, "signature")?,
                }
            }
            "redacted_thinking" => Self::Redacted(
                data["data"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        ModelError::internal(
                            "Missing redacted block data",
                            "invalid_stream_content",
                        )
                    })?
                    .to_owned(),
            ),
            "tool_use" => {
                let id = string(data, "id")?.to_owned();
                let name = string(data, "name")?.to_owned();
                if id.trim().is_empty()
                    || name.trim().is_empty()
                    || data.get("input").is_some_and(|v| !v.is_object())
                {
                    return Err(invalid_call());
                }
                event = Some(StreamEvent::ToolUseStart {
                    id: id.clone(),
                    name: name.clone(),
                });
                Self::Tool {
                    id,
                    name,
                    input: Input::Start(data.get("input").cloned()),
                }
            }
            "" => return Err(invalid_call()),
            other => Self::Other(other.to_owned()),
        };
        Ok((block, event))
    }

    pub(super) fn delta(&mut self, data: &Value) -> Result<Option<StreamEvent>, ModelError> {
        let event = match (self, string(data, "type")?) {
            (Self::Text(text), "text_delta") => {
                let delta = string(data, "text")?;
                text.push_str(delta);
                StreamEvent::Text {
                    delta: delta.to_owned(),
                }
            }
            (Self::Thinking { text, .. }, "thinking_delta") => {
                let delta = string(data, "thinking")?;
                text.push_str(delta);
                StreamEvent::Thinking {
                    delta: delta.to_owned(),
                }
            }
            (Self::Thinking { signature, .. }, "signature_delta") => {
                signature.push_str(string(data, "signature")?);
                return Ok(None);
            }
            (Self::Tool { id, name, input }, "input_json_delta") => {
                check(data, "id", id)?;
                check(data, "name", name)?;
                let delta = string(data, "partial_json")?;
                match input {
                    Input::Start(value) => {
                        // Only the empty placeholder can precede streamed arguments.
                        if value
                            .as_ref()
                            .and_then(Value::as_object)
                            .is_some_and(|o| !o.is_empty())
                        {
                            return Err(invalid_call());
                        }
                        *input = Input::Fragments(delta.to_owned());
                    }
                    Input::Fragments(raw) => raw.push_str(delta),
                }
                StreamEvent::ToolUseArgsChunk {
                    id: id.clone(),
                    delta: delta.to_owned(),
                }
            }
            (Self::Text(_), "citations_delta") | (Self::Other(_), _) => return Ok(None),
            _ => return Err(invalid_call()),
        };
        Ok(Some(event))
    }

    pub(super) fn finish(
        self,
        snapshot: Option<&Value>,
        content: &mut Vec<ContentBlock>,
    ) -> Result<Option<StreamEvent>, ModelError> {
        let data = snapshot.unwrap_or(&Value::Null);
        if snapshot.is_some() && !data.is_object() {
            return Err(invalid_call());
        }
        let mut event = None;
        let block = match self {
            Self::Text(text) => {
                check(data, "type", "text")?;
                check(data, "text", &text)?;
                ContentBlock::Text(text)
            }
            Self::Thinking { text, signature } => {
                check(data, "type", "thinking")?;
                check(data, "thinking", &text)?;
                let signature = if signature.is_empty() {
                    data.get("signature")
                        .map(|_| string(data, "signature").map(str::to_owned))
                        .transpose()?
                } else {
                    check(data, "signature", &signature)?;
                    Some(signature)
                };
                event = Some(StreamEvent::ThinkingEnd {
                    signature: signature.clone(),
                    provider_details: None,
                });
                ContentBlock::Thinking {
                    text: Some(text),
                    signature,
                    provider_details: None,
                }
            }
            Self::Redacted(opaque) => {
                check(data, "type", "redacted_thinking")?;
                check(data, "data", &opaque)?;
                ContentBlock::Thinking {
                    text: None,
                    signature: None,
                    provider_details: Some(json!({"type":"redacted_thinking","data":opaque})),
                }
            }
            Self::Tool { id, name, input } => {
                check(data, "type", "tool_use")?;
                check(data, "id", &id)?;
                check(data, "name", &name)?;
                let input = match input {
                    Input::Start(value) => value.ok_or_else(invalid_call)?,
                    Input::Fragments(raw) => parse_json(&raw).map_err(|_| invalid_call())?,
                };
                if !input.is_object() || data.get("input").is_some_and(|v| v != &input) {
                    return Err(invalid_call());
                }
                event = Some(StreamEvent::ToolUseEnd { id: id.clone() });
                ContentBlock::ToolUse { id, name, input }
            }
            Self::Other(kind) => {
                check(data, "type", &kind)?;
                return Ok(None);
            }
        };
        content.push(block);
        Ok(event)
    }
}
