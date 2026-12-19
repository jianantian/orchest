//! OpenAI Chat profile + construction (ADR-0002 Phase 3).
//!
//! Unknown models may request reasoning without advertising support.

mod request;
use crate::{
    protocol::Protocol,
    reasoning::{qualified, streaming_plan},
    ModelAdapter,
};

use std::env;

use orchest_protocol::{ChatModel, ProtocolError};
use orchest_provider_core::registry::ProviderConfig;

use crate::protocol::{
    AdjustmentSpec, AppliedValue, OptionSupport, ProviderProfile, RequestOption, ResolvedModel,
};
use crate::{
    defaults, CacheCapability, CapabilitySource, ModelCapabilities, ModelError,
    ReasoningCapability, ThinkingLevel,
};

use request::normalize_chat_url;

/// The OpenAI Chat profile.
pub struct OpenAiProfile;

/// The singleton attached to the OpenAI `ProviderEntry`.
pub static OPENAI_PROFILE: OpenAiProfile = OpenAiProfile;

impl OpenAiProfile {
    pub(crate) fn reasoning(cx: &ResolvedModel<'_>) -> Option<bool> {
        if let Some(row) = cx.catalog {
            return Some(row.thinking.is_some());
        }
        match (cx.direct, cx.model) {
            (true, "o3-mini") => Some(true),
            (true, "gpt-4o" | "gpt-4o-mini") => Some(false),
            _ => None,
        }
    }
}

impl ProviderProfile for OpenAiProfile {
    fn validate_functions(
        &self,
        cx: &ResolvedModel<'_>,
        level: ThinkingLevel,
        functions: bool,
    ) -> Result<(), ModelError> {
        if cx.direct && crate::reasoning::qualified(cx.model) {
            if functions {
                crate::reasoning::streaming_plan(cx.model, false, true, Some(level))?;
            }
        } else if level == ThinkingLevel::Disabled {
            return Err(ModelError::internal(
                "Explicit none unverified",
                "unsupported_reasoning",
            ));
        }
        Ok(())
    }

    fn chat_content_after_results(&self) -> bool {
        true
    }
    fn chat_input_audio(&self) -> bool {
        true
    }
    fn chat_image_input(&self, _: &ResolvedModel<'_>) -> crate::protocol::ImageInputSupport {
        crate::protocol::ImageInputSupport::Supported
    }
    fn chat_token_limit_field(&self) -> &'static str {
        "max_completion_tokens"
    }

    fn option_support(&self, cx: &ResolvedModel<'_>, option: RequestOption) -> OptionSupport {
        match option {
            RequestOption::Reasoning => {
                if Self::reasoning(cx) != Some(false) {
                    OptionSupport::Supported
                } else {
                    OptionSupport::Unsupported {
                        strict_error: Some((
                            "unsupported_reasoning_model",
                            "model does not declare OpenAI reasoning support",
                        )),
                        disables_thinking: true,
                        adjustment: Some(AdjustmentSpec {
                            option: "thinking",
                            applied: AppliedValue::Str("Off"),
                            reason: "unsupported_reasoning_model",
                        }),
                    }
                }
            }
            RequestOption::ThinkingBudget => OptionSupport::Unsupported {
                strict_error: Some((
                    "unsupported_thinking_budget",
                    "thinking_budget_tokens is not supported by OpenAI",
                )),
                disables_thinking: false,
                adjustment: Some(AdjustmentSpec {
                    option: "thinking_budget_tokens",
                    applied: AppliedValue::Null,
                    reason: "unsupported_by_provider",
                }),
            },
            RequestOption::ReasoningOutputExclusion => OptionSupport::Supported,
        }
    }

    fn capabilities(&self, cx: &ResolvedModel<'_>) -> ModelCapabilities {
        let supports_reasoning = Self::reasoning(cx).unwrap_or(false);
        ModelCapabilities {
            streaming: true,
            tool_use: true,
            parallel_tool_use: true,
            reasoning: ReasoningCapability {
                supported: supports_reasoning,
                efforts: if supports_reasoning {
                    vec![
                        ThinkingLevel::Low,
                        ThinkingLevel::Medium,
                        ThinkingLevel::High,
                    ]
                } else {
                    vec![]
                },
                budget_tokens: false,
                output_exclusion: false,
                replay_metadata_required: false,
            },
            prompt_cache: CacheCapability {
                supported: true,
                explicit_breakpoints: false,
                long_ttl: false,
            },
            max_output_tokens: cx.facts.max_output_tokens,
            context_window_size: cx.facts.context_window_size,
            source: CapabilitySource::Static,
            pricing: cx.facts.pricing.clone(),
        }
    }
}

/// Resolve the OpenAI API key (explicit `config` or `OPENAI_API_KEY`).
fn resolve_api_key(config: &ProviderConfig) -> Result<String, ModelError> {
    config
        .api_key
        .clone()
        .or_else(|| env::var("OPENAI_API_KEY").ok())
        .ok_or_else(|| {
            ModelError::internal(
                "OPENAI_API_KEY not set and no api_key provided",
                "missing_api_key",
            )
        })
}

/// Resolve the OpenAI endpoint (config / `OPENAI_API_URL` / `OPENAI_BASE_URL` /
/// default) and append the canonical Chat path.
pub(crate) fn resolve_url(config_api_url: Option<&str>) -> Result<String, ModelError> {
    let api_url = config_api_url
        .map(String::from)
        .or_else(|| env::var("OPENAI_API_URL").ok())
        .or_else(|| env::var("OPENAI_BASE_URL").ok())
        .unwrap_or_else(|| defaults::openai::API_URL.to_string());
    if api_url.trim().is_empty() {
        return Err(ModelError::internal(
            "OpenAI API URL cannot be empty",
            "invalid_api_url",
        ));
    }
    Ok(normalize_chat_url(&api_url))
}

/// ADR-0002 Chat construction: builds the shared [`ChatAdapter`](crate::chat)
/// with OpenAI's resolved endpoint + profile (referenced as data by the OpenAI
/// `ProviderEntry.build_adapter`; no provider-name match in the core).
#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (workspace convention)
pub fn build_chat_adapter(
    config: &ProviderConfig,
    resolved: &ResolvedModel<'_>,
) -> Result<Box<dyn ChatModel>, ProtocolError> {
    let api_key = resolve_api_key(config).map_err(ProtocolError::from)?;
    if resolved.protocol == crate::protocol::Protocol::Responses {
        return build_responses(config, resolved, api_key).map_err(ProtocolError::from);
    }
    let api_url = resolve_url(config.api_url.as_deref()).map_err(ProtocolError::from)?;
    crate::chat::ChatAdapter::build(config, resolved, api_key, api_url)
}

pub(crate) const ENDPOINT: &str = "https://api.openai.com/v1/responses";

pub(crate) fn responses_url(value: Option<&str>) -> Result<String, ModelError> {
    let base = value
        .map(str::to_owned)
        .or_else(|| std::env::var("OPENAI_API_URL").ok())
        .or_else(|| std::env::var("OPENAI_BASE_URL").ok())
        .unwrap_or_else(|| ENDPOINT.into());
    match base.trim().trim_end_matches('/') {
        "https://api.openai.com" | "https://api.openai.com/v1" | ENDPOINT => Ok(ENDPOINT.into()),
        _ => Err(ModelError::internal(
            "Responses requires the official OpenAI endpoint",
            "invalid_api_url",
        )),
    }
}

fn build_responses(
    config: &ProviderConfig,
    cx: &ResolvedModel<'_>,
    key: String,
) -> Result<Box<dyn ModelAdapter>, ModelError> {
    let endpoint = responses_url(config.api_url.as_deref())?;
    if !qualified(cx.model) {
        return Err(ModelError::internal(
            "Unverified Responses model",
            "unsupported_model",
        ));
    }
    let (_, catalog) = crate::catalog::deployment_model(
        "openai",
        Protocol::Chat,
        crate::defaults::openai::API_URL,
        cx.model,
    );
    let facts = cx.facts.with_catalog(catalog);
    facts.check_output(config.max_tokens)?;
    let mut caps = OPENAI_PROFILE.capabilities(&ResolvedModel {
        catalog,
        direct: true,
        facts: &facts,
        ..*cx
    });
    caps.reasoning.efforts = streaming_plan(cx.model, true, false, None)?.exact_levels;
    caps.reasoning.replay_metadata_required = true;
    let target =
        crate::routing::Target::new(endpoint, &[("authorization", format!("Bearer {key}"))])?;
    crate::responses::build(cx, config.max_tokens, target, facts, caps)
}

#[cfg(test)]
mod tests;
