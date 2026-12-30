use super::{bind, target, Api, Deployment, Requirements, Target};
use crate::{
    protocol::{canonical_chat_capabilities, ResolvedModel},
    ChatModelFacts, ModelAdapter, ModelError, ThinkingLevel,
};
use orchest_protocol::CapabilitySource;

/// Bind a trusted, versioned API root to a single inference endpoint without
/// discovery, catalog lookup or environment credentials. The raw model ID is
/// sent unchanged. Supply e.g. `https://gateway.example/team/v1` without the
/// final `/responses` or `/messages`. Only these two APIs are supported.
///
/// Streaming text and tool use are assumed. No reasoning effort is verified.
/// With default compatibility, Medium (the SDK default) is treated as Off.
/// The response records this adjustment. Auto cache markers are omitted and
/// Long cache requests are rejected.
/// Use Off explicitly in strict mode. Other efforts and budgets are rejected.
pub fn bind_explicit(
    api: Api,
    api_root: &str,
    api_key: &str,
    model: &str,
) -> Result<Box<dyn ModelAdapter>, ModelError> {
    explicit(api, api_root, api_key, model, None)
}

/// Like [bind_explicit], with deployment-declared reasoning choices.
/// Declare Disabled separately if supported. Off always omits controls.
/// Messages uses enabled + output_config.effort, Responses uses reasoning.effort.
/// Requests use the SDK default Medium unless the caller selects another level.
/// Strict rejects undeclared choices. Coerce omits them. On success, the
/// reasoning_wire adjustment reports only the requested level and sent fields,
/// never a claim about how much reasoning the server performed.
pub fn bind_explicit_with_reasoning(
    api: Api,
    api_root: &str,
    api_key: &str,
    model: &str,
    efforts: impl IntoIterator<Item = ThinkingLevel>,
) -> Result<Box<dyn ModelAdapter>, ModelError> {
    explicit(
        api,
        api_root,
        api_key,
        model,
        Some(efforts.into_iter().collect()),
    )
}

fn explicit(
    api: Api,
    api_root: &str,
    api_key: &str,
    model: &str,
    efforts: Option<Vec<ThinkingLevel>>,
) -> Result<Box<dyn ModelAdapter>, ModelError> {
    let (provider, suffix) = match api {
        Api::Responses => ("openai", "responses"),
        Api::Messages => ("anthropic", "messages"),
        Api::Chat => {
            return Err(ModelError::internal(
                "Expected Responses or Messages",
                "unsupported_api",
            ))
        }
    };
    let root = target::trusted_root(api_root)?;
    let path = root.path().trim_end_matches('/');
    if path.ends_with("/responses") || path.ends_with("/messages") {
        return Err(ModelError::internal(
            "Expected an API root without an inference endpoint",
            "invalid_api_url",
        ));
    }
    if model.trim().is_empty() {
        return Err(ModelError::internal("Missing model ID", "invalid_model"));
    }
    let deployment = Deployment::new(provider, api_key)?;
    let mut headers = Vec::new();
    deployment.add_auth(api, &mut headers);
    let root = root.as_str().trim_end_matches('/');
    let target = Target::new(format!("{root}/{suffix}"), &headers)?;
    let facts = ChatModelFacts::default();
    let cx = ResolvedModel {
        provider: deployment.entry,
        protocol: api.protocol(),
        model,
        direct: false,
        catalog: None,
        facts: &facts,
    };
    let mut caps = canonical_chat_capabilities(&cx);
    caps.source = CapabilitySource::Assumed;
    caps.parallel_tool_use = false;
    caps.prompt_cache.supported = false;
    caps.reasoning.replay_metadata_required = true;
    let binding = if let Some(mut levels) = efforts {
        levels.retain(|level| *level != ThinkingLevel::Off);
        caps.reasoning.supported = levels.iter().any(|l| *l != ThinkingLevel::Disabled);
        caps.reasoning.efforts = levels;
        bind::Binding::Declared
    } else {
        bind::Binding::Conservative
    };
    let request = Requirements {
        api: Some(api),
        tools: true,
        effort: Some(ThinkingLevel::Off),
        ..Default::default()
    };
    bind::bind(&cx, target, caps, request, binding)
}
