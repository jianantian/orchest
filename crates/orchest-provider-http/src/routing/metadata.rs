//! Lower the provider's model defaults plus each route's overrides separately.
//! Never combine capabilities from sibling entries.
use super::{Api, Route};
use crate::{discovery::DiscoveredModel, protocol::ProviderEntry, ModelError, ThinkingLevel};
use orchest_protocol::Modality;
use serde_json::Value;

fn flag(value: &Value) -> Option<bool> {
    value.as_bool().or_else(|| value["supported"].as_bool())
}
fn supported(local: &Value, global: &Value, default: bool) -> bool {
    flag(local).or_else(|| flag(global)).unwrap_or(default)
}
fn efforts(local: &Value, global: &Value, api: Api) -> Vec<ThinkingLevel> {
    use ThinkingLevel::*;
    if !supported(local, global, true) {
        return vec![];
    }
    let levels = local
        .get("effort")
        .or_else(|| global.get("effort"))
        .and_then(Value::as_array);
    let mut result = vec![];
    for level in [Disabled, Minimal, Low, Medium, High, XHigh, Max] {
        if api == Api::Messages && level == Minimal {
            continue;
        }
        if levels.is_some_and(|list| list.iter().any(|v| v == crate::reasoning::name(level)))
            || (level == Disabled
                && api == Api::Messages
                && supported(&local["toggle"], &global["toggle"], false))
        {
            result.push(level);
        }
    }
    result
}

fn route(api: Api, row: &DiscoveredModel, meta: &Value) -> Route {
    let common = row.capabilities.as_ref().unwrap_or(&Value::Null);
    let caps = &meta["capabilities"];
    let limit = |name: &str| {
        meta["limit"]
            .get(name)
            .or_else(|| row.limit.as_ref()?.get(name))
            .and_then(Value::as_u64)
    };
    let modalities = meta
        .pointer("/modalities/input")
        .or_else(|| caps.pointer("/modalities/input"))
        .or_else(|| row.modalities.as_ref()?.get("input"))
        .and_then(Value::as_array);
    let mut inputs = vec![];
    if modalities.is_none_or(|list| list.iter().any(|v| v == "text")) {
        inputs.push(Modality::Text);
    }
    if modalities.is_some_and(|list| {
        list.iter()
            .filter_map(Value::as_str)
            .any(|v| v == "image" || v.starts_with("image/"))
    }) {
        inputs.push(Modality::Image);
    }
    if api == Api::Chat
        && modalities.is_some_and(|items| {
            items.iter().any(|v| {
                matches!(
                    v.as_str(),
                    Some("audio" | "audio/wav" | "audio/mpeg" | "audio/mp3")
                )
            })
        })
    {
        inputs.push(Modality::Audio);
    }
    let replay = match meta
        .pointer("/compatibility/reasoning_field")
        .and_then(Value::as_str)
    {
        Some("reasoning_content") => Some("reasoning_content"),
        Some("reasoning") => Some("reasoning"),
        _ => None,
    };
    Route {
        api,
        streaming: supported(&caps["streaming"], &common["streaming"], true),
        tools: supported(&caps["tools"], &common["tools"], false),
        efforts: efforts(&caps["reasoning"], &common["reasoning"], api),
        inputs,
        context_window: limit("context").or(row.context_window),
        max_input_tokens: limit("input").or(row.max_input_tokens),
        max_output_tokens: limit("output")
            .or(row.max_output_tokens)
            .and_then(|n| u32::try_from(n).ok()),
        replay,
    }
}

pub(super) fn routes(
    entry: &ProviderEntry,
    model: &str,
    row: Option<&DiscoveredModel>,
    direct: bool,
) -> Result<Vec<Route>, ModelError> {
    let map = row.and_then(|r| r.api.as_ref());
    let mut result = vec![];
    for api in [Api::Responses, Api::Messages, Api::Chat] {
        if !entry.protocols.contains(&api.protocol()) {
            continue;
        }
        if let (Some(row), Some(map)) = (row, map) {
            let Some(meta) = map
                .as_object()
                .and_then(|m| m.iter().find(|(k, _)| Api::parse(k) == Some(api)))
                .map(|(_, v)| v)
                .filter(|v| v.is_object())
            else {
                continue;
            };
            if flag(meta) == Some(false)
                || (api == Api::Chat
                    && meta
                        .pointer("/compatibility/reasoning_field")
                        .is_some_and(|field| {
                            !matches!(field.as_str(), Some("reasoning_content" | "reasoning"))
                        }))
            {
                continue;
            }
            result.push(route(api, row, meta));
        } else if direct {
            let (_, catalog) = crate::catalog::deployment_model(
                "openai",
                super::Protocol::Chat,
                crate::defaults::openai::API_URL,
                model,
            );
            result.push(Route {
                api,
                streaming: true,
                tools: true,
                inputs: vec![Modality::Text, Modality::Image],
                efforts: crate::reasoning::streaming_plan(
                    model,
                    api == Api::Responses,
                    false,
                    None,
                )?
                .exact_levels,
                context_window: catalog.map(|c| c.context_window),
                max_input_tokens: catalog.and_then(|c| c.max_input_tokens),
                max_output_tokens: catalog.and_then(|c| c.max_output_tokens),
                replay: None,
            });
        }
    }
    if result.is_empty() {
        return Err(ModelError::internal(
            "No supported API metadata for this model",
            "unknown_capability",
        ));
    }
    Ok(result)
}
