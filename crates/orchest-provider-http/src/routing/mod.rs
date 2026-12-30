//! Deployment-scoped model routing. Discovery never supplies an inference URL.
//! The wire adapters are immutable once bound, including during retries.
mod bind;
mod explicit;
pub use explicit::{bind_explicit, bind_explicit_with_reasoning};
mod metadata;
mod native;
pub use native::{NativeClient, NativeEvent};
mod plan;
mod target;
pub use plan::{ModelRoutes, Plan, Requirements, Route};

use crate::{
    discovery::{ModelDiscovery, ModelPage},
    protocol::{self, Protocol, ProviderEntry},
    ModelError,
};

use std::sync::atomic::{AtomicU64, Ordering};
pub(crate) use target::Target;

/// Public API identifiers, independent of provider aliases and model ID syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Api {
    Chat,
    Responses,
    Messages,
}

impl Api {
    fn protocol(self) -> Protocol {
        match self {
            Self::Chat => Protocol::Chat,
            Self::Responses => Protocol::Responses,
            Self::Messages => Protocol::Messages,
        }
    }
    fn parse(s: &str) -> Option<Self> {
        match s {
            "chat-completions" | "chat" => Some(Self::Chat),
            "responses" => Some(Self::Responses),
            "messages" => Some(Self::Messages),
            _ => None,
        }
    }
}

/// Create one deployment per credential and trusted service root. Go session
/// headers are supplied separately when binding a conversation.
pub struct Deployment {
    entry: &'static ProviderEntry,
    key: String,
    base: String,
    scope: u64,
}
static NEXT_SCOPE: AtomicU64 = AtomicU64::new(1);

impl Deployment {
    /// Use explicit credentials and built-in endpoints. No environment fallbacks.
    pub fn new(provider: &str, key: &str) -> Result<Self, ModelError> {
        let entry = protocol::provider_entry(provider)
            .filter(|e| matches!(e.name, "openai" | "opencode-go" | "anthropic"))
            .ok_or_else(|| {
                ModelError::internal(
                    "Provider has no model routing profile",
                    "unsupported_provider",
                )
            })?;
        if key.trim().is_empty() || reqwest::header::HeaderValue::from_str(key.trim()).is_err() {
            return Err(ModelError::internal(
                "Invalid deployment credential",
                "invalid_api_key",
            ));
        }
        Ok(Self {
            entry,
            key: key.trim().into(),
            base: entry.default_base_url.into(),
            scope: NEXT_SCOPE.fetch_add(1, Ordering::Relaxed),
        })
    }

    /// Explicitly authorize this service root for both listing and inference.
    /// Supply the root before the provider-specific /v1 or /openai/v1 suffix.
    pub fn with_base_url(mut self, base: &str) -> Result<Self, ModelError> {
        self.base = target::trusted_root(base)?
            .as_str()
            .trim_end_matches('/')
            .into();
        self.scope = NEXT_SCOPE.fetch_add(1, Ordering::Relaxed);
        Ok(self)
    }

    pub fn discovery(&self) -> Result<ModelDiscovery, ModelError> {
        let mut listing = ModelDiscovery::new(self.entry.name, &self.key)
            .and_then(|d| d.with_endpoint(&format!("{}/v1/models", self.base)))
            .map_err(ModelError::from)?;
        listing.scope = Some(self.scope);
        Ok(listing)
    }

    /// A page must come from this deployment. The raw ID is never split.
    /// Without metadata, only qualified direct OpenAI models have joint facts.
    pub fn routes<'a>(
        &'a self,
        page: Option<&ModelPage>,
        model: &str,
    ) -> Result<ModelRoutes<'a>, ModelError> {
        let row = if let Some(page) = page {
            if page.scope != Some(self.scope) || page.provider != self.entry.name {
                return Err(ModelError::internal(
                    "Discovery belongs to another deployment",
                    "deployment_mismatch",
                ));
            }
            let mut rows = page.models.iter().filter(|m| m.id == model);
            let row = rows.next().ok_or_else(|| {
                ModelError::internal("Model absent from discovery page", "unknown_model")
            })?;
            if rows.next().is_some() {
                return Err(ModelError::internal(
                    "Duplicate model ID",
                    "ambiguous_model",
                ));
            }
            Some(row)
        } else {
            None
        };
        let direct = self.entry.name == "openai"
            && self.base == self.entry.default_base_url
            && crate::reasoning::qualified(model);
        let routes = metadata::routes(self.entry, model, row, direct)?;
        let recommended = row
            .and_then(|r| r.recommended_api.as_deref())
            .and_then(Api::parse);
        Ok(ModelRoutes {
            deployment: self,
            model: model.into(),
            routes,
            recommended,
            direct,
        })
    }
}
