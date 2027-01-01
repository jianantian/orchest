//! Reasoning preflight for Chat and explicit OpenAI Responses. Reports the SDK request, never a server's internal effort.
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
                Wire::Disabled => {
                    matches!(self.requested, ThinkingLevel::Off | ThinkingLevel::Disabled)
                }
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
        Ok(
            if body["thinking"]["type"] == "disabled" || body["reasoning_effort"] == "none" {
                Wire::Disabled
            } else if let Some(value) = body["reasoning_effort"].as_str() {
                Wire::Effort(value.to_owned())
            } else {
                Wire::Omitted
            },
        )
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
        if direct && provider.name == "openai" && qualified(route.model) {
            levels.push(Disabled);
        }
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

/// Shared by request encoders and the content-free explicit binding report.
pub(crate) fn apply_effort(body: &mut serde_json::Value, protocol: Protocol, level: ThinkingLevel) {
    if level == ThinkingLevel::Off {
        return;
    }
    match protocol {
        Protocol::Messages if level == ThinkingLevel::Disabled => {
            body["thinking"] = json!({"type":"disabled"})
        }
        Protocol::Messages => {
            body["thinking"] = json!({"type":"enabled"});
            body["output_config"] = json!({"effort":name(level)});
        }
        Protocol::Responses => body["reasoning"] = json!({"effort":name(level)}),
        Protocol::Chat => {}
    }
}

pub(crate) fn name(level: ThinkingLevel) -> &'static str {
    use ThinkingLevel::*;
    match level {
        Off => "off",
        Disabled => "none",
        Minimal => "minimal",
        Low => "low",
        Medium => "medium",
        High => "high",
        XHigh => "xhigh",
        Max => "max",
        _ => "",
    }
}

/// Joint streaming support for a specific official OpenAI route and tool set.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct StreamingPlan {
    /// None means the SDK default (Medium). Off explicitly requests omission.
    pub requested: Option<ThinkingLevel>,
    pub wire: Wire,
    /// Includes Disabled for explicit none. Omission is never an exact effort.
    pub exact_levels: Vec<ThinkingLevel>,
}

pub(crate) fn qualified(model: &str) -> bool {
    matches!(
        model,
        "gpt-6-luna" | "gpt-5.4-mini" | "gpt-5.4-nano" | "gpt-5.4" | "gpt-5.5"
    )
}

pub(crate) fn streaming_plan(
    model: &str,
    responses: bool,
    functions: bool,
    requested: Option<ThinkingLevel>,
) -> Result<StreamingPlan, ModelError> {
    use ThinkingLevel::*;
    let mut exact_levels = vec![Disabled];
    if responses || !functions {
        exact_levels.extend([Low, Medium, High]);
    }
    if responses {
        exact_levels.push(XHigh);
    }
    if responses && model == "gpt-6-luna" {
        exact_levels.push(Max);
    }
    let wire = match requested.unwrap_or_default() {
        Off if responses || !functions || model != "gpt-6-luna" => Wire::Omitted,
        Disabled => Wire::Disabled,
        l if exact_levels.contains(&l) => Wire::Effort(name(l).into()),
        _ => {
            return Err(ModelError::internal(
                "Unsupported effort for this route and function set",
                "unsupported_tool_reasoning",
            ))
        }
    };
    Ok(StreamingPlan {
        requested,
        wire,
        exact_levels,
    })
}

/// Check streaming support before admission. Never rewrites an explicit route.
/// Unknown models and non-official endpoints have no verified joint matrix.
pub fn openai_streaming(
    config: &ProviderRuntimeConfig,
    functions: bool,
    requested: Option<ThinkingLevel>,
) -> Result<StreamingPlan, ModelError> {
    let route = crate::normalize_provider_model(&config.model)?;
    let unknown = || ModelError::internal("Unverified OpenAI deployment", "unknown_capability");
    if route.provider != "openai" || !qualified(route.model) {
        return Err(unknown());
    }
    let url = config.api_url.as_deref();
    let responses = match route.protocol.unwrap_or(Protocol::Chat) {
        Protocol::Responses => {
            providers::openai::responses_url(url)?;
            true
        }
        Protocol::Chat
            if providers::openai::resolve_url(url)? == crate::defaults::openai::API_URL =>
        {
            false
        }
        _ => return Err(unknown()),
    };
    streaming_plan(route.model, responses, functions, requested)
}
