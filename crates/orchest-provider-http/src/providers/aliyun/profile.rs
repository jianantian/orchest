//! Aliyun (通义千问) Chat [`ProviderProfile`] (ADR-0002 Phase 3).
//!
//! Qwen is OpenAI-compatible Chat over the shared [`ChatAdapter`](crate::chat)
//! with a binary thinking dialect: top-level `enable_thinking` +
//! `thinking_budget`, `reasoning_content` SSE deltas, implicit context cache,
//! and catalog-driven capability facts. Thinking levels carry no wire effort
//! dial — every non-Off level enables thinking; depth is steered by
//! `thinking_budget`. No reasoning replay is required on tool continuation.
//! Anchor: `docs/external/aliyun/qwen4-chat.md`.

use serde_json::{json, Value};

use crate::catalog::Modality;
use crate::protocol::{
    AdjustmentSpec, AppliedValue, ImageInputSupport, OptionSupport, ProviderProfile, RequestOption,
    ResolvedModel,
};
use crate::{
    CacheCapability, CachePolicy, CapabilitySource, ModelCapabilities, OptionAdjustment,
    ReasoningCapability, RequestOptions, ThinkingLevel, TokenUsage,
};

/// The Aliyun (Qwen) Chat profile.
pub struct AliyunProfile;

/// The singleton attached to the Aliyun `ProviderEntry`.
pub static ALIYUN_PROFILE: AliyunProfile = AliyunProfile;

impl AliyunProfile {
    fn supports_thinking(cx: &ResolvedModel<'_>) -> bool {
        cx.catalog.map(|m| m.thinking.is_some()).unwrap_or(false)
    }
}

impl ProviderProfile for AliyunProfile {
    fn lower_options(
        &self,
        _cx: &ResolvedModel<'_>,
        options: &RequestOptions,
        body: &mut Value,
    ) -> Vec<OptionAdjustment> {
        let mut adjustments = Vec::new();
        let thinking_enabled = options.thinking != ThinkingLevel::Off;

        body["enable_thinking"] = json!(thinking_enabled);
        if thinking_enabled {
            if let Some(budget) = options.thinking_budget_tokens {
                body["thinking_budget"] = json!(budget);
            }
        }

        // Qwen context cache is fully implicit — explicit retention degrades.
        if options.cache_policy != CachePolicy::Auto && options.cache_policy != CachePolicy::None {
            adjustments.push(OptionAdjustment {
                option: "cache_policy".into(),
                requested: json!(format!("{:?}", options.cache_policy)),
                applied: json!("Auto"),
                reason: "aliyun_cache_automatic".into(),
            });
        }

        // Sampling stays available in both thinking and non-thinking modes.
        if let Some(temp) = options.temperature {
            body["temperature"] = json!(temp);
        }
        if let Some(tp) = options.top_p {
            body["top_p"] = json!(tp);
        }

        adjustments
    }

    fn option_support(&self, cx: &ResolvedModel<'_>, option: RequestOption) -> OptionSupport {
        match option {
            // Unknown models may request thinking; a listed non-thinking row
            // gates silently (no error, no adjustment).
            RequestOption::Reasoning => {
                if cx.catalog.is_none() || Self::supports_thinking(cx) {
                    OptionSupport::Supported
                } else {
                    OptionSupport::Unsupported {
                        strict_error: None,
                        disables_thinking: true,
                        adjustment: None,
                    }
                }
            }
            // Qwen caps reasoning depth with `thinking_budget`.
            RequestOption::ThinkingBudget => OptionSupport::Supported,
            RequestOption::ReasoningOutputExclusion => OptionSupport::Unsupported {
                strict_error: Some((
                    "unsupported_reasoning_output_exclusion",
                    "Aliyun Qwen does not support output exclusion for reasoning",
                )),
                disables_thinking: true,
                adjustment: Some(AdjustmentSpec {
                    option: "include_thinking",
                    applied: AppliedValue::Bool(false),
                    reason: "thinking_disabled_for_output_exclusion",
                }),
            },
        }
    }

    fn chat_image_input(&self, cx: &ResolvedModel<'_>) -> ImageInputSupport {
        // Only an explicit text-only row can rule out image input.
        let supported = cx
            .catalog
            .is_none_or(|c| c.input_modalities.contains(&Modality::Image));
        if supported {
            ImageInputSupport::Supported
        } else {
            ImageInputSupport::Unsupported {
                strict_error: Some((
                    "unsupported_image_input",
                    "Aliyun Qwen model does not accept image input",
                )),
            }
        }
    }

    fn chat_sse_reasoning(
        &self,
        _cx: &ResolvedModel<'_>,
    ) -> (Option<&'static str>, Option<&'static str>) {
        (Some("reasoning_content"), None)
    }

    fn interpret_usage(
        &self,
        cx: &ResolvedModel<'_>,
        _raw: &Value,
        usage: &mut TokenUsage,
    ) -> Vec<OptionAdjustment> {
        // Implicit context cache reports hits only; no write-side billing token.
        usage.cache_write_tokens = 0;
        if usage.input_tokens == 0 && usage.output_tokens == 0 {
            crate::telemetry::record_usage_missing(cx.provider.name, cx.model);
            vec![OptionAdjustment {
                option: "usage".into(),
                requested: json!(null),
                applied: json!(null),
                reason: "usage_not_reported".into(),
            }]
        } else {
            Vec::new()
        }
    }

    fn capabilities(&self, cx: &ResolvedModel<'_>) -> ModelCapabilities {
        let thinks = Self::supports_thinking(cx);
        ModelCapabilities {
            streaming: true,
            tool_use: true,
            parallel_tool_use: true,
            reasoning: ReasoningCapability {
                supported: thinks,
                efforts: if thinks {
                    // Binary enable_thinking: every non-Off level lowers to
                    // enabled; depth is steered by thinking_budget.
                    vec![
                        ThinkingLevel::Minimal,
                        ThinkingLevel::Low,
                        ThinkingLevel::Medium,
                        ThinkingLevel::High,
                        ThinkingLevel::XHigh,
                        ThinkingLevel::Max,
                    ]
                } else {
                    vec![]
                },
                budget_tokens: thinks,
                output_exclusion: false,
                replay_metadata_required: false,
            },
            prompt_cache: CacheCapability {
                supported: true,
                explicit_breakpoints: false,
                long_ttl: false,
            },
            // Hard ceiling across modes: the thinking-mode cap when declared.
            max_output_tokens: cx
                .facts
                .max_output_tokens
                .max(crate::chat::thinking_output_cap(cx.facts, cx.catalog)),
            context_window_size: cx.facts.context_window_size,
            source: CapabilitySource::Static,
            pricing: cx.facts.pricing.clone(),
        }
    }
}
