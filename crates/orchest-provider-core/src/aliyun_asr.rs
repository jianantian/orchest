//! Shared validation for Aliyun HTTP and WebSocket ASR dialects.

use orchest_protocol::{AsrCapability, ErrorCode, ProtocolError};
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
    let messages: Vec<ContextMessage> = serde_json::from_value(raw.clone()).map_err(|error| {
        ProtocolError::new(
            ErrorCode::InvalidRequest,
            format!("invalid Aliyun ASR context: {error}"),
        )
    })?;

    let mut user_count = 0usize;
    let mut assistant_count = 0usize;
    let mut pending_user_chars = None;
    for message in &messages {
        if message.text.is_empty() {
            return Err(invalid_request("context text cannot be empty"));
        }
        match message.role {
            ContextRole::User => {
                if pending_user_chars.is_some() {
                    return Err(invalid_request(
                        "each context round must place assistant after user",
                    ));
                }
                user_count += 1;
                pending_user_chars = Some(message.text.chars().count());
            }
            ContextRole::Assistant => {
                let Some(user_chars) = pending_user_chars.take() else {
                    return Err(invalid_request(
                        "assistant context must follow its user context",
                    ));
                };
                assistant_count += 1;
                if user_chars + message.text.chars().count() > 400 {
                    return Err(invalid_request(
                        "one context round cannot exceed 400 characters",
                    ));
                }
            }
        }
    }
    if user_count > 5 || assistant_count > 5 {
        return Err(invalid_request(
            "Aliyun ASR context allows at most 5 messages per role",
        ));
    }
    if pending_user_chars.is_some_and(|count| count > 400) {
        return Err(invalid_request(
            "one context round cannot exceed 400 characters",
        ));
    }
    Ok(messages)
}

fn invalid_request(message: &str) -> ProtocolError {
    ProtocolError::new(ErrorCode::InvalidRequest, message)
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
            MaxSentenceSilence,
            SpeechNoiseThreshold,
            IntermediateResultEnabled,
            DisfluencyRemovalEnabled,
        ],
        _ => &[],
    }
}

#[allow(clippy::result_large_err)] // justified: ProtocolError carries provider diagnostics
pub fn set_language(
    model: &str,
    parameters: &mut Map<String, Value>,
    language: &str,
) -> Result<(), ProtocolError> {
    if !capabilities(model).is_empty() && parameters.contains_key("language_hints") {
        return Err(invalid_request("choose either language or language_hints"));
    }
    parameters.insert("language_hints".into(), serde_json::json!([language]));
    Ok(())
}

fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn valid_vocabulary(value: &Value) -> bool {
    let Some(words) = value.as_object() else {
        return false;
    };
    let mut boosted = 0;
    for (term, weight) in words {
        if term.trim().is_empty() {
            return false;
        }
        match weight.as_u64() {
            Some(1..=5) => (),
            Some(50) => boosted += 1,
            _ => return false,
        }
    }
    boosted <= 50
}

/// Check known Qwen 3.1 parameters after transport-specific normalization.
/// Unknown options pass through so a vendor extension needs no SDK release.
#[allow(clippy::result_large_err)] // justified: ProtocolError carries provider diagnostics
pub fn validate_parameters(
    model: &str,
    parameters: &Map<String, Value>,
) -> Result<(), ProtocolError> {
    use AsrCapability::*;
    let supported = capabilities(model);
    if supported.is_empty() {
        return Ok(());
    }
    for key in [
        VadModel,
        MaxSentenceSilence,
        SpeechNoiseThreshold,
        IntermediateResultEnabled,
        DisfluencyRemovalEnabled,
    ] {
        if parameters.contains_key(key.name()) && !supported.contains(&key) {
            return Err(unsupported(model, key.name()));
        }
    }
    if parameters.contains_key("semantic_punctuation_enabled") {
        return Err(unsupported(model, "semantic_punctuation_enabled"));
    }
    for (name, value) in parameters {
        let valid = match name.as_str() {
            "vocabulary" => valid_vocabulary(value),
            "vocabulary_id" => nonempty(value),
            "language_hints" => value
                .as_array()
                .is_some_and(|hints| (1..=4).contains(&hints.len()) && hints.iter().all(nonempty)),
            "vad_model" => matches!(
                value.as_str(),
                Some("near_meeting_16k" | "far_field_meeting_16k")
            ),
            "max_sentence_silence" => matches!(value.as_u64(), Some(200..=6000)),
            "speech_noise_threshold" => value.as_f64().is_some_and(|x| (-1.0..=1.0).contains(&x)),
            "intermediate_result_enabled" | "disfluency_removal_enabled" => value.is_boolean(),
            "sample_rate" if model == MESSAGE => value.as_u64() == Some(16000),
            _ => true,
        };
        if !valid {
            return Err(ProtocolError::new(
                ErrorCode::InvalidRequest,
                format!("invalid {name} for {model}"),
            ));
        }
    }
    Ok(())
}

fn unsupported(model: &str, name: &str) -> ProtocolError {
    ProtocolError::new(
        ErrorCode::UnsupportedOption,
        format!("{model} does not support {name}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn validate(model: &str, options: Value) -> Result<(), ErrorCode> {
        validate_parameters(model, options.as_object().unwrap()).map_err(|e| e.code)
    }

    #[test]
    fn shared_options_accept_limits_and_reject_malformed_input() {
        let boosted = |n| {
            (0..n)
                .map(|i| (format!("term{i}"), json!(50)))
                .collect::<Map<_, _>>()
        };
        for model in [BATCH, STREAMING, MESSAGE] {
            for options in [
                json!({"vocabulary":boosted(50)}),
                json!({"vocabulary":{"a":1,"b":5},"vocabulary_id":"team","language_hints":["zh","en","ja","ko"],"future_option":true}),
            ] {
                assert_eq!(validate(model, options), Ok(()));
            }
            for options in [
                json!({"vocabulary":boosted(51)}),
                json!({"vocabulary":{"x":0}}),
                json!({"vocabulary":{"x":6}}),
                json!({"vocabulary":{"x":1.5}}),
                json!({"vocabulary":{" ":5}}),
                json!({"vocabulary":[]}),
                json!({"vocabulary_id":""}),
                json!({"language_hints":["a","b","c","d","e"]}),
                json!({"language_hints":"zh"}),
                json!({"language_hints":[""]}),
            ] {
                assert_eq!(validate(model, options), Err(ErrorCode::InvalidRequest));
            }
        }
    }

    #[test]
    fn vad_and_message_options_are_model_specific() {
        for model in [STREAMING, MESSAGE] {
            for options in [
                json!({"vad_model":"near_meeting_16k","max_sentence_silence":200,"speech_noise_threshold":-1}),
                json!({"vad_model":"far_field_meeting_16k","max_sentence_silence":6000,"speech_noise_threshold":1}),
            ] {
                assert_eq!(validate(model, options.clone()), Ok(()));
                assert_eq!(validate(BATCH, options), Err(ErrorCode::UnsupportedOption));
            }
            for options in [
                json!({"max_sentence_silence":199}),
                json!({"max_sentence_silence":6001}),
                json!({"speech_noise_threshold":-1.01}),
                json!({"speech_noise_threshold":1.01}),
                json!({"vad_model":"near"}),
            ] {
                assert_eq!(validate(model, options), Err(ErrorCode::InvalidRequest));
            }
            assert_eq!(
                validate(model, json!({"semantic_punctuation_enabled":true})),
                Err(ErrorCode::UnsupportedOption)
            );
        }
        for key in ["intermediate_result_enabled", "disfluency_removal_enabled"] {
            assert_eq!(validate(MESSAGE, json!({key:true})), Ok(()));
            assert_eq!(
                validate(MESSAGE, json!({key:1})),
                Err(ErrorCode::InvalidRequest)
            );
            for model in [STREAMING, BATCH] {
                assert_eq!(
                    validate(model, json!({key:true})),
                    Err(ErrorCode::UnsupportedOption)
                );
            }
        }
        assert_eq!(
            validate(MESSAGE, json!({"sample_rate":48000})),
            Err(ErrorCode::InvalidRequest)
        );
    }

    #[test]
    fn unlisted_and_legacy_models_keep_their_options_and_language_precedence() {
        for model in ["private/team", "qwen-audio-3.0-asr-flash-streaming"] {
            let mut opts = json!({"language_hints":["en"], "vad_model":"custom"});
            set_language(model, opts.as_object_mut().unwrap(), "zh").unwrap();
            assert_eq!(opts["language_hints"], json!(["zh"]));
            assert_eq!(validate(model, opts), Ok(()));
        }
    }
}
