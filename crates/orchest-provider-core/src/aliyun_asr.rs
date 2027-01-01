//! Shared request mapping and error handling for Aliyun HTTP and WebSocket ASR dialects.

use orchest_protocol::{AsrCapability, ErrorCode, ProtocolError, UpstreamErrorDetail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContextRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextMessage {
    pub role: ContextRole,
    pub text: String,
}

#[allow(clippy::result_large_err)] // justified: ProtocolError carries provider diagnostics by workspace convention
pub fn parse_context(options: &Value) -> Result<Vec<ContextMessage>, ProtocolError> {
    let Some(raw) = options.get("context") else {
        return Ok(Vec::new());
    };
    serde_json::from_value(raw.clone()).map_err(|error| {
        ProtocolError::new(
            ErrorCode::InvalidRequest,
            format!("invalid Aliyun ASR context: {error}"),
        )
    })
}

pub const STREAMING: &str = "qwen-audio-3.1-asr-flash-streaming";
pub const MESSAGE: &str = "qwen-audio-3.1-asr-flash-message";
pub const BATCH: &str = "qwen-audio-3.1-asr-flash";

/// Capability names double as request keys. Keep unlisted models on the
/// existing passthrough path, including private deployment names.
pub fn capabilities(model: &str) -> &'static [AsrCapability] {
    use AsrCapability::*;
    match model {
        BATCH => &[Vocabulary, VocabularyId, Context, LanguageHints],
        STREAMING => &[
            Vocabulary,
            VocabularyId,
            Context,
            LanguageHints,
            ServerEndpointing,
            VadModel,
            SegmentTiming,
            MaxSentenceSilence,
            SpeechNoiseThreshold,
        ],
        MESSAGE => &[
            Vocabulary,
            VocabularyId,
            Context,
            LanguageHints,
            ServerEndpointing,
            VadModel,
            SegmentTiming,
            MaxSentenceSilence,
            SpeechNoiseThreshold,
            IntermediateResultEnabled,
            DisfluencyRemovalEnabled,
        ],
        _ => &[],
    }
}

/// Explicit vendor hints take precedence over the single-language shortcut.
pub fn set_language(parameters: &mut Map<String, Value>, language: &str) {
    parameters
        .entry("language_hints")
        .or_insert_with(|| serde_json::json!([language]));
}

/// Retain the entire response for callers while exposing a stable SDK error category.
pub fn upstream_error(kind: ErrorCode, body: Value, fallback: &str) -> ProtocolError {
    let detail = body
        .get("header")
        .or_else(|| body.get("error").filter(|e| e.is_object()))
        .unwrap_or(&body);
    let code = detail
        .get("error_code")
        .or_else(|| detail.get("code"))
        .filter(|v| !v.is_null())
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string())
        });
    let message = detail
        .get("error_message")
        .or_else(|| detail.get("message"))
        .and_then(Value::as_str)
        .or_else(|| body.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut error = ProtocolError::new(
        kind,
        message.as_deref().or(code.as_deref()).unwrap_or(fallback),
    )
    .with_provider("aliyun");
    error.upstream = Some(
        UpstreamErrorDetail {
            code,
            message,
            body: Some(body),
        }
        .into(),
    );
    error
}

pub fn http_error(status: u16, bytes: &[u8]) -> ProtocolError {
    let body = serde_json::from_slice(bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(bytes).into_owned()));
    upstream_error(
        ErrorCode::ProviderHttpError,
        body,
        &format!("Aliyun ASR HTTP {status}"),
    )
    .with_status(status)
}
