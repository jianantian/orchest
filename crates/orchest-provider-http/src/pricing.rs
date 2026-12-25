//! Execution facts for one Chat or Messages deployment.

use crate::{LlmModelEntry, ModelError, ModelPricing, TokenUsage};

/// Optional overrides for a single adapter. Missing fields inherit only
/// exact matches at the built-in endpoint. Rates are per million tokens.
#[derive(Clone, Debug, Default)]
pub struct ChatModelFacts {
    pub context_window_size: Option<u64>,
    /// Hard output limit, independent of the requested completion length.
    pub max_output_tokens: Option<u32>,
    /// Only USD rates produce a dollar estimate. Zero rates mean free.
    pub pricing: Option<ModelPricing>,
}

/// Validate a requested completion length against an explicit output ceiling.
pub(crate) fn check_output_limit(
    requested: Option<u32>,
    ceiling: Option<u32>,
) -> Result<(), ModelError> {
    if let Some(n) = requested {
        if n == 0 || ceiling.is_some_and(|limit| n > limit) {
            return Err(ModelError::internal(
                "max_tokens must be positive and within max_output_tokens",
                "invalid_max_tokens",
            ));
        }
    }
    Ok(())
}

impl ChatModelFacts {
    #[cfg(test)]
    pub(crate) const UNKNOWN: Self = Self {
        context_window_size: None,
        max_output_tokens: None,
        pricing: None,
    };

    pub(crate) fn validate(&self) -> Result<(), ModelError> {
        if self.context_window_size == Some(0) || self.max_output_tokens == Some(0) {
            return Err(ModelError::internal(
                "context_window_size and max_output_tokens must be positive",
                "invalid_model_limits",
            ));
        }
        let Some(price) = &self.pricing else {
            return Ok(());
        };
        let mut last = None;
        for (i, tier) in price.tiers.iter().enumerate() {
            let r = &tier.rates;
            let rates = [
                Some(r.text_input_per_million),
                Some(r.text_output_per_million),
                r.audio_input_per_million,
                r.image_input_per_million,
                r.video_input_per_million,
                r.cache_read_per_million,
                r.cache_write_per_million,
            ];
            if rates
                .into_iter()
                .flatten()
                .any(|v| !v.is_finite() || v < 0.0)
                || (i > 0
                    && (last.is_none() || tier.max_input_tokens.is_some_and(|n| Some(n) <= last)))
            {
                return Err(ModelError::internal(
                    "invalid pricing rates or tier order",
                    "invalid_pricing",
                ));
            }
            last = tier.max_input_tokens;
        }
        if price.currency.trim().is_empty() || price.tiers.is_empty() {
            return Err(ModelError::internal(
                "pricing requires currency and tiers",
                "invalid_pricing",
            ));
        }
        Ok(())
    }

    pub(crate) fn with_catalog(&self, row: Option<&LlmModelEntry>) -> Self {
        Self {
            context_window_size: self
                .context_window_size
                .or_else(|| row.map(|m| m.context_window)),
            max_output_tokens: self
                .max_output_tokens
                .or_else(|| row.and_then(|m| m.max_output_tokens)),
            pricing: self
                .pricing
                .clone()
                .or_else(|| row.and_then(|m| m.pricing.clone())),
        }
    }

    pub(crate) fn check_output(&self, requested: Option<u32>) -> Result<(), ModelError> {
        check_output_limit(requested, self.max_output_tokens)
    }

    pub(crate) fn cost_usd(&self, usage: &TokenUsage) -> Option<f64> {
        if usage.input_tokens == 0
            && usage.output_tokens == 0
            && usage.cache_read_tokens == 0
            && usage.cache_write_tokens == 0
            && usage.audio_input_tokens == 0
            && usage.image_input_tokens == 0
            && usage.video_input_tokens == 0
        {
            return None;
        }
        self.pricing
            .as_ref()
            .filter(|p| p.currency == "USD")
            .map(|p| p.calculate(usage))
    }
}
