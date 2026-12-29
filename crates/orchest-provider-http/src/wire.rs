//! Shared byte framing and terminal invariants for the three HTTP model streams.
use crate::{ContentBlock, ModelError, StopReason};
use orchest_provider_core::sse::{SseDecoder, SseEvent};
use serde_json::Value;
use std::collections::HashSet;

pub(crate) use orchest_protocol::parse_unique_json as parse_json;

pub(crate) fn event_type<'a>(
    label: Option<&'a str>,
    data: &'a Value,
) -> Result<&'a str, ModelError> {
    let invalid = || ModelError::internal("Invalid SSE event type", "stream_error");
    let label = label.filter(|s| !matches!(*s, "" | "message"));
    let kind = data
        .get("type")
        .map(|v| v.as_str().ok_or_else(invalid))
        .transpose()?;
    if !data.is_object() || matches!((label,kind), (Some(a),Some(b)) if a != b) {
        return Err(invalid());
    }
    let event = kind
        .or(label)
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    if event != "error" && !data["error"].is_null() {
        return Err(stream_error(data));
    }
    Ok(event)
}

#[derive(Default)]
pub(crate) struct Frames {
    decoder: SseDecoder,
    line: Vec<u8>,
    after_cr: bool,
}

impl Frames {
    // Decode at a line boundary, never at an arbitrary network chunk boundary.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<SseEvent>, ModelError> {
        let mut out = Vec::new();
        for &byte in bytes {
            let skip = self.after_cr && byte == b'\n';
            self.after_cr = byte == b'\r';
            if skip {
                continue;
            }
            if !matches!(byte, b'\r' | b'\n') {
                self.line.push(byte);
                continue;
            }
            self.line.push(b'\n');
            let line = std::str::from_utf8(&self.line)
                .map_err(|_| ModelError::internal("Invalid SSE UTF-8", "invalid_utf8"))?;
            out.extend(self.decoder.push(line));
            self.line.clear();
        }
        out.retain(|f| !f.data.is_empty() || f.event.as_deref() == Some("error"));
        Ok(out)
    }
}

pub fn invalid_call() -> ModelError {
    ModelError::internal(
        "Invalid or incomplete function call",
        "invalid_tool_arguments",
    )
}

/// Usage-only frames can follow a stop. A later frame must never turn
/// a refusal, truncation or other terminal decision into permission to call.
pub(crate) fn record_stop(
    current: &mut Option<StopReason>,
    reason: StopReason,
) -> Result<(), ModelError> {
    if current.as_ref().is_some_and(|previous| previous != &reason) {
        return Err(ModelError::internal(
            "Conflicting stream stop reasons",
            "stream_error",
        ));
    }
    *current = Some(reason);
    Ok(())
}

pub fn validate_calls(content: &[ContentBlock], reason: &StopReason) -> Result<(), ModelError> {
    let mut ids = HashSet::new();
    for block in content {
        if let ContentBlock::ToolUse { id, name, input } = block {
            if *reason != StopReason::ToolUse
                || id.trim().is_empty()
                || name.trim().is_empty()
                || !ids.insert(id)
                || !input.is_object()
            {
                return Err(invalid_call());
            }
        }
    }
    if *reason == StopReason::ToolUse && ids.is_empty() {
        return Err(invalid_call());
    }
    Ok(())
}

pub fn stream_error(v: &Value) -> ModelError {
    let mut err = ModelError::internal("Provider reported a stream error", "upstream_stream_error");
    err.upstream =
        crate::UpstreamErrorDetail::sanitized(v.get("error").unwrap_or(v)).map(Into::into);
    err.status = match v["error"]["type"].as_str().or(v["code"].as_str()) {
        Some("overloaded_error") => Some(529),
        Some("rate_limit_error" | "rate_limit_exceeded") => Some(429),
        Some("authentication_error") => Some(401),
        Some("invalid_request_error") => Some(400),
        _ => None,
    };
    err
}

pub fn response_error(v: &Value) -> ModelError {
    if v["type"] == "response.failed" || v["response"]["status"] == "failed" {
        let mut err = ModelError::internal("Responses generation failed", "response_failed");
        err.upstream =
            crate::UpstreamErrorDetail::sanitized(&v["response"]["error"]).map(Into::into);
        return err;
    }
    let code = match v["response"]["incomplete_details"]["reason"].as_str() {
        Some("max_output_tokens") => "max_output_tokens",
        Some("content_filter") => "content_filter",
        _ => "response_incomplete",
    };
    ModelError::internal("Responses generation incomplete", code)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_every_byte() {
        let mut frames = Frames::default();
        let events: Vec<_> = ":ping\r\nevent:test\r\ndata:你💡\r\ndata: x\r\n\r\n"
            .bytes()
            .flat_map(|b| frames.push(&[b]).unwrap())
            .collect();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event.as_deref(), Some("test"));
        assert_eq!(events[0].data, "你💡\nx");
        assert!(frames.push(b"data:\xff\n").is_err());
    }
}
