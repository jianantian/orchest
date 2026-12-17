//! Chat reasoning preflight. Reports the SDK request, never a server's internal effort.
use crate::{
    discovery::ModelPage,
    protocol::{self, Protocol, ResolvedModel, CANONICAL_CHAT},
    providers, ChatModelFacts, ModelError, ProviderRuntimeConfig,
};
use orchest_protocol::{RequestOptions, ThinkingLevel};
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Control {
    Unknown,
    Fixed,
    Selectable(Vec<ThinkingLevel>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Wire {
    Omitted,
    Disabled,
    Effort(String),
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ReasoningPlan {
    pub control: Control,
    pub requested: ThinkingLevel,
    pub wire: Wire,
}
impl ReasoningPlan {
    /// True only for an advertised choice sent without conversion.
    pub fn exact(&self) -> bool {
        matches!(&self.control, Control::Selectable(levels) if levels.contains(&self.requested))
            && match &self.wire {
                Wire::Disabled => self.requested == ThinkingLevel::Off,
                Wire::Effort(s) => name(self.requested) == s,
                Wire::Omitted => false,
            }
    }
}

/// Preview Chat options without network access. Only pass discovery results
/// obtained with this deployment's credentials and endpoint. Pass None to use
/// direct catalog evidence alone. Unknown models never inherit family defaults.
pub fn preflight(
    config: &ProviderRuntimeConfig,
    page: Option<&ModelPage>,
    options: &RequestOptions,
) -> Result<ReasoningPlan, ModelError> {
    let route = crate::normalize_provider_model(&config.model)?;
    let provider = protocol::provider_entry(route.provider)
        .ok_or_else(|| crate::unknown_provider(route.provider))?;
    if route
        .protocol
        .or_else(|| protocol::auto_detect_protocol(provider, route.model))
        != Some(Protocol::Chat)
    {
        return Err(ModelError::internal(
            "expected Chat",
            "unsupported_protocol",
        ));
    }
    let url = config.api_url.as_deref();
    let endpoint = match provider.name {
        "openai" => providers::openai::resolve_url(url)?,
        "deepseek" => providers::deepseek::resolve_url(url)?,
        "opencode-go" => String::new(),
        _ => {
            return Err(ModelError::internal(
                "reasoning preflight unavailable",
                "unsupported_provider",
            ))
        }
    };
    let row = page
        .map(|p| {
            p.models
                .iter()
                .find(|m| p.provider == provider.name && m.id == route.model)
                .ok_or_else(|| {
                    ModelError::internal("discovery does not match route", "invalid_model")
                })
        })
        .transpose()?;
    let (direct, catalog) =
        crate::catalog::deployment_model(provider.name, Protocol::Chat, &endpoint, route.model);
    let cx = ResolvedModel {
        provider,
        protocol: Protocol::Chat,
        model: route.model,
        catalog,
        direct,
        facts: &ChatModelFacts::default(),
    };
    let profile = provider
        .profile_for(Protocol::Chat)
        .unwrap_or(&CANONICAL_CHAT);
    let lower = |opts: &RequestOptions| -> Result<Wire, ModelError> {
        let (effective, _) = protocol::resolve_chat_preflight(profile, &cx, opts)?;
        let mut body = json!({});
        profile.lower_options(&cx, &effective, &mut body);
        Ok(if body["thinking"]["type"] == "disabled" {
            Wire::Disabled
        } else if let Some(value) = body["reasoning_effort"].as_str() {
            Wire::Effort(value.to_owned())
        } else {
            Wire::Omitted
        })
    };
    let wire = lower(options)?;
    let reported = row
        .and_then(|m| match provider.name {
            "opencode-go" => m.capabilities.as_ref()?.pointer("/reasoning/effort"),
            _ => m.effort.as_ref()?.get("supported_levels"),
        })
        .and_then(|v| v.as_array());
    let fixed = match provider.name {
        "openai" => providers::openai::OpenAiProfile::reasoning(&cx) == Some(false),
        "opencode-go" => {
            row.and_then(|m| {
                m.capabilities
                    .as_ref()?
                    .pointer("/reasoning/supported")?
                    .as_bool()
            }) == Some(false)
        }
        _ => catalog.is_some_and(|c| c.thinking.is_none()) && reported.is_none(),
    };
    let caps = profile.capabilities(&cx).reasoning;
    let control = if fixed {
        Control::Fixed
    } else if reported.is_none() && !caps.supported {
        Control::Unknown
    } else {
        use ThinkingLevel::*;
        let mut levels = Vec::new();
        for level in [Off, Minimal, Low, Medium, High, XHigh, Max] {
            let mut candidate = options.clone();
            candidate.thinking = level;
            match lower(&candidate) {
                Ok(Wire::Disabled) if level == Off => levels.push(level),
                Ok(Wire::Effort(s))
                    if name(level) == s
                        && reported.map_or_else(
                            || caps.efforts.contains(&level),
                            |list| list.iter().any(|v| v == &s),
                        ) =>
                {
                    levels.push(level)
                }
                _ => {}
            }
        }
        Control::Selectable(levels)
    };
    Ok(ReasoningPlan {
        control,
        requested: options.thinking,
        wire,
    })
}

fn name(level: ThinkingLevel) -> &'static str {
    use ThinkingLevel::*;
    match level {
        Off => "off",
        Minimal => "minimal",
        Low => "low",
        Medium => "medium",
        High => "high",
        XHigh => "xhigh",
        Max => "max",
        _ => "",
    }
}
