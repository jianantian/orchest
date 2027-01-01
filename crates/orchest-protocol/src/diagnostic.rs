//! Safe projection of model failures. Never copy an arbitrary provider message.
use crate::{ModelError, UpstreamErrorDetail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ModelFailureStage {
    Transport,
    Timeout,
    Http,
    Stream,
}

/// Details available without access to provider payloads. Absence means unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFailure {
    pub stage: ModelFailureStage,
    pub status: Option<u16>,
    pub category: Option<String>,
    pub parameter: Option<String>,
    pub retry_after_secs: Option<u64>,
}

fn category(value: &str) -> Option<&str> {
    matches!(
        value,
        "invalid_request_error"
            | "invalid_request"
            | "invalid_parameter"
            | "invalid_value"
            | "invalid_type"
            | "unsupported_parameter"
            | "unsupported_value"
            | "missing_required_parameter"
            | "authentication_error"
            | "invalid_api_key"
            | "permission_error"
            | "not_found_error"
            | "model_not_found"
            | "request_too_large"
            | "rate_limit_error"
            | "rate_limit_exceeded"
            | "insufficient_quota"
            | "overloaded_error"
            | "api_error"
            | "server_error"
            | "context_length_exceeded"
            | "context_window_exceeded"
            | "content_filter"
    )
    .then_some(value)
}

fn parameter(value: &str) -> Option<&str> {
    matches!(
        value,
        "model"
            | "input"
            | "messages"
            | "system"
            | "instructions"
            | "max_tokens"
            | "max_output_tokens"
            | "temperature"
            | "top_p"
            | "top_k"
            | "stop_sequences"
            | "stream"
            | "tools"
            | "tool_choice"
            | "parallel_tool_calls"
            | "response_format"
            | "thinking"
            | "thinking.budget_tokens"
            | "reasoning"
            | "reasoning.effort"
            | "text.format"
            | "store"
            | "service_tier"
            | "metadata"
    )
    .then_some(value)
}

impl UpstreamErrorDetail {
    /// Project a provider's error object onto a closed set of literal tokens.
    /// The optional body is reconstructed and contains only the recognized parameter.
    pub fn sanitized(error: &Value) -> Option<Self> {
        let code = ["code", "type"]
            .into_iter()
            .find_map(|field| category(error.get(field)?.as_str()?));
        let param = parameter(
            error
                .get("param")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
        if code.is_none() && param.is_none() {
            return None;
        }
        Some(Self {
            code: code.map(str::to_owned),
            message: None,
            body: param.map(|name| serde_json::json!({"param":name})),
        })
    }
}

impl ModelFailure {
    /// Rebuild a minimal legacy detail at a routing boundary.
    pub fn sanitized_upstream(&self) -> Option<UpstreamErrorDetail> {
        UpstreamErrorDetail::sanitized(&serde_json::json!({
            "type":self.category, "param":self.parameter
        }))
    }
}

impl ModelError {
    /// No provider message, request ID, URL or unrecognized token is propagated.
    pub fn diagnostic(&self) -> Option<ModelFailure> {
        use ModelFailureStage::*;
        let stage = match self.code.as_deref() {
            Some("timeout") => Timeout,
            Some("request_failed") => Transport,
            Some("http_rejection") => Http,
            Some(
                "stream_error"
                | "stream_interrupted"
                | "invalid_json"
                | "invalid_utf8"
                | "upstream_stream_error"
                | "response_failed"
                | "response_incomplete"
                | "max_output_tokens"
                | "content_filter"
                | "invalid_tool_arguments"
                | "invalid_stream_content",
            ) => Stream,
            _ => return None,
        };
        let detail = self.upstream.as_deref();
        Some(ModelFailure {
            stage,
            status: self.status,
            category: detail
                .and_then(|d| category(d.code.as_deref()?))
                .map(str::to_owned),
            parameter: detail
                .and_then(|d| parameter(d.body.as_ref()?.get("param")?.as_str()?))
                .map(str::to_owned),
            retry_after_secs: self.retry_after_secs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_input_failure_is_not_a_stream_error() {
        assert!(
            ModelError::internal("Invalid image source", "invalid_content")
                .diagnostic()
                .is_none()
        );
    }
}
