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

use crate::{ContentBlock, ModelError, StopReason, StreamEvent, TokenUsage, UpstreamErrorDetail};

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

// Accumulates per-content-block state across the three SSE events that
// bracket each block (content_block_start / content_block_delta* / content_block_stop).
struct BlockState {
    block_type: Option<String>,
    block_id: Option<String>,
    block_name: Option<String>,
    text: String,
    thinking_text: String,
    signature: String,
    tool_input_json: String,
    saw_json_delta: bool,
    initial_input: Option<Value>,
    redacted: Option<String>,
}

impl BlockState {
    fn new() -> Self {
        Self {
            block_type: None,
            block_id: None,
            block_name: None,
            text: String::new(),
            thinking_text: String::new(),
            signature: String::new(),
            tool_input_json: String::new(),
            saw_json_delta: false,
            initial_input: None,
            redacted: None,
        }
    }

    async fn on_start(&mut self, block: &Value, tx: Option<&mpsc::Sender<StreamEvent>>) {
        self.block_type = block.get("type").and_then(|v| v.as_str()).map(String::from);
        self.block_id = block.get("id").and_then(|v| v.as_str()).map(String::from);
        self.block_name = block.get("name").and_then(|v| v.as_str()).map(String::from);
        self.redacted = block["data"].as_str().map(str::to_owned);
        self.text = block["text"].as_str().unwrap_or_default().to_owned();
        self.thinking_text = block["thinking"].as_str().unwrap_or_default().to_owned();
        self.signature = block["signature"].as_str().unwrap_or_default().to_owned();
        self.tool_input_json.clear();
        self.saw_json_delta = false;
        self.initial_input = block.get("input").cloned();

        if let Some(tx) = tx {
            match self.block_type.as_deref() {
                Some("thinking") => {
                    let _ = tx.send(StreamEvent::ThinkingStart).await;
                }
                Some("tool_use") => {
                    let _ = tx
                        .send(StreamEvent::ToolUseStart {
                            id: self.block_id.clone().unwrap_or_default(),
                            name: self.block_name.clone().unwrap_or_default(),
                        })
                        .await;
                }
                _ => {}
            }
        }
    }

    async fn on_delta(
        &mut self,
        delta: &Value,
        first_token_latency: &mut Option<Duration>,
        start: Instant,
        tx: Option<&mpsc::Sender<StreamEvent>>,
    ) {
        match delta.get("type").and_then(|v| v.as_str()).unwrap_or("") {
            "text_delta" => {
                if let Some(text) = delta.get("text").and_then(|v| v.as_str()) {
                    first_token_latency.get_or_insert_with(|| start.elapsed());
                    self.text.push_str(text);
                    if let Some(tx) = tx {
                        let _ = tx
                            .send(StreamEvent::Text {
                                delta: text.to_string(),
                            })
                            .await;
                    }
                }
            }
            "input_json_delta" => {
                if let Some(partial) = delta.get("partial_json").and_then(|v| v.as_str()) {
                    first_token_latency.get_or_insert_with(|| start.elapsed());
                    self.saw_json_delta = true;
                    self.tool_input_json.push_str(partial);
                    if let Some(tx) = tx {
                        if let Some(id) = &self.block_id {
                            let _ = tx
                                .send(StreamEvent::ToolUseArgsChunk {
                                    id: id.clone(),
                                    delta: partial.to_string(),
                                })
                                .await;
                        }
                    }
                }
            }
            "signature_delta" => {
                if let Some(fragment) = delta["signature"].as_str() {
                    self.signature.push_str(fragment);
                }
            }
            "thinking_delta" => {
                if let Some(text) = delta.get("thinking").and_then(|v| v.as_str()) {
                    self.thinking_text.push_str(text);
                    if let Some(tx) = tx {
                        let _ = tx
                            .send(StreamEvent::Thinking {
                                delta: text.to_string(),
                            })
                            .await;
                    }
                }
            }
            _ => {}
        }
    }

    async fn on_stop(
        &mut self,
        data: &Value,
        content_blocks: &mut Vec<ContentBlock>,
        tx: Option<&mpsc::Sender<StreamEvent>>,
    ) -> Result<(), ModelError> {
        match self.block_type.as_deref() {
            Some("text") => {
                content_blocks.push(ContentBlock::Text(self.text.clone()));
            }
            Some("tool_use") => {
                let input: Value = if !self.saw_json_delta {
                    self.initial_input
                        .take()
                        .ok_or_else(crate::wire::invalid_call)?
                } else {
                    serde_json::from_str(&self.tool_input_json)
                        .map_err(|_| crate::wire::invalid_call())?
                };
                if !input.is_object() {
                    return Err(crate::wire::invalid_call());
                }
                let id = self.block_id.clone().unwrap_or_default();
                content_blocks.push(ContentBlock::ToolUse {
                    id: id.clone(),
                    name: self.block_name.clone().unwrap_or_default(),
                    input,
                });
                if let Some(tx) = tx {
                    let _ = tx.send(StreamEvent::ToolUseEnd { id }).await;
                }
            }
            Some("thinking") => {
                let signature = data
                    .get("content_block")
                    .and_then(|b| b.get("signature"))
                    .and_then(|v| v.as_str())
                    .map(String::from)
                    .or_else(|| {
                        (!self.signature.is_empty()).then(|| std::mem::take(&mut self.signature))
                    });
                let thinking_text = Some(std::mem::take(&mut self.thinking_text));
                content_blocks.push(ContentBlock::Thinking {
                    text: thinking_text,
                    signature: signature.clone(),
                    provider_details: None,
                });
                if let Some(tx) = tx {
                    let _ = tx
                        .send(StreamEvent::ThinkingEnd {
                            signature,
                            provider_details: None,
                        })
                        .await;
                }
            }
            Some("redacted_thinking") => {
                let opaque = self
                    .redacted
                    .take()
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| {
                        ModelError::internal("Missing redacted block data", "invalid_content")
                    })?;
                content_blocks.push(ContentBlock::Thinking {
                    text: None,
                    signature: None,
                    provider_details: Some(json!({"type":"redacted_thinking","data":opaque})),
                });
            }
            _ => {}
        }
        self.block_type = None;
        self.block_id = None;
        self.block_name = None;
        Ok(())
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
    let mut index = None;
    let mut block = BlockState::new();
    let mut content_blocks: Vec<ContentBlock> = Vec::new();
    let mut usage = TokenUsage::default();
    let mut stop_reason = None;
    let mut got_message_stop = false;
    let mut first_token_latency: Option<Duration> = None;

    while let Some(chunk_result) = stream.next().await {
        let chunk = chunk_result.map_err(|e| ModelError {
            message: e.to_string(),
            code: Some("stream_error".into()),
            provider: Some(provider.into()),
            status: None,
            retry_after_secs: None,
            upstream: None,
        })?;
        for frame in frames.push(&chunk)? {
            let event_data = frame.data;
            let data: Value = serde_json::from_str(&event_data).map_err(|e| ModelError {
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

            let event_type = frame
                .event
                .as_deref()
                .or_else(|| data["type"].as_str())
                .unwrap_or("");
            let incoming = data["index"].as_u64();
            if matches!(event_type, "content_block_delta" | "content_block_stop")
                && (block.block_type.is_none() || index != incoming)
            {
                return Err(crate::wire::invalid_call());
            }
            match event_type {
                "error" => return Err(crate::wire::stream_error(&data)),
                "content_block_start" => {
                    if stop_reason.is_some() || block.block_type.is_some() {
                        return Err(crate::wire::invalid_call());
                    }
                    index = incoming;
                    if let Some(b) = data.get("content_block") {
                        block.on_start(b, tx).await;
                    }
                }
                "content_block_delta" => {
                    if let Some(delta) = data.get("delta") {
                        if delta["type"] == "input_json_delta"
                            && (block.block_type.as_deref() != Some("tool_use")
                                || !delta["partial_json"].is_string())
                        {
                            return Err(crate::wire::invalid_call());
                        }
                        block
                            .on_delta(delta, &mut first_token_latency, start, tx)
                            .await;
                    }
                }
                "content_block_stop" => {
                    block.on_stop(&data, &mut content_blocks, tx).await?;
                }
                "message_delta" => {
                    let reason = &data["delta"]["stop_reason"];
                    if !reason.is_null() {
                        if block.block_type.is_some() {
                            return Err(crate::wire::invalid_call());
                        }
                        let raw = reason.as_str().ok_or_else(crate::wire::invalid_call)?;
                        crate::wire::record_stop(&mut stop_reason, map_stop_reason(raw))?;
                    }
                    if let Some(u) = data.get("usage") {
                        if let Some(ot) = u.get("output_tokens").and_then(|v| v.as_u64()) {
                            usage.output_tokens = ot;
                        }
                    }
                }
                "message_start" => {
                    if let Some(msg) = data.get("message") {
                        if let Some(u) = msg.get("usage") {
                            if let Some(it) = u.get("input_tokens").and_then(|v| v.as_u64()) {
                                usage.input_tokens = it;
                            }
                            if let Some(cr) =
                                u.get("cache_read_input_tokens").and_then(|v| v.as_u64())
                            {
                                usage.cache_read_tokens = cr;
                            }
                            if let Some(cw) = u
                                .get("cache_creation_input_tokens")
                                .and_then(|v| v.as_u64())
                            {
                                usage.cache_write_tokens = cw;
                            }
                        }
                    }
                }
                "message_stop" => {
                    got_message_stop = true;
                    break;
                }
                _ => {}
            }
        }
        if got_message_stop {
            break;
        }
    }

    if !got_message_stop {
        return Err(ModelError {
            message: "SSE stream ended without message_stop".into(),
            code: Some("stream_interrupted".into()),
            provider: Some(provider.into()),
            status: None,
            retry_after_secs: None,
            upstream: None,
        });
    }

    if block.block_type.is_some() {
        return Err(crate::wire::invalid_call());
    }
    let stop_reason = stop_reason.unwrap_or(StopReason::EndTurn);
    crate::wire::validate_calls(&content_blocks, &stop_reason)?;
    Ok(StreamOutcome {
        content: content_blocks,
        usage,
        stop_reason,
        first_token_latency,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
