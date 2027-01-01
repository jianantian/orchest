//! Encode only explicit controls. No model name or deployment inference here.
use crate::{routing::Api, ModelError, RequestOptions, ResponseFormat, ToolDef};
use orchest_protocol::ToolChoice;
use serde_json::{json, Value};

fn unsupported() -> ModelError {
    ModelError::internal(
        "Generation options cannot be represented on this route",
        "unsupported_option",
    )
}

pub(crate) fn apply(
    api: Api,
    opts: &RequestOptions,
    tools: &[ToolDef],
    body: &mut Value,
) -> Result<(), ModelError> {
    let Some(g) = opts.generation.as_deref() else {
        return Ok(());
    };
    if let Some(format) = &g.output_schema {
        if opts.response_format != ResponseFormat::Text
            || !format.schema.is_object()
            || format.name.is_empty()
            || format.name.len() > 64
            || !format
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(unsupported());
        }
        match api {
            Api::Chat => {
                body["response_format"] = json!({"type":"json_schema","json_schema":{"name":format.name,"schema":format.schema,"strict":true}})
            }
            Api::Responses => {
                body["text"]["format"] = json!({"type":"json_schema","name":format.name,"schema":format.schema,"strict":true})
            }
            Api::Messages => {
                body["output_config"]["format"] =
                    json!({"type":"json_schema","schema":format.schema})
            }
        }
    }
    if let Some(summary) = g.reasoning_summary {
        if api != Api::Responses
            || !opts.include_thinking
            || opts.thinking == crate::ThinkingLevel::Disabled
        {
            return Err(unsupported());
        }
        body["reasoning"]["summary"] = json!(summary);
    }
    if !g.stop.is_empty() {
        if g.stop.iter().any(String::is_empty) {
            return Err(unsupported());
        }
        match api {
            Api::Chat if g.stop.len() <= 4 => body["stop"] = json!(g.stop),
            Api::Messages => body["stop_sequences"] = json!(g.stop),
            _ => return Err(unsupported()),
        }
    }
    if tools.is_empty()
        && (g.tool_choice.is_some() || g.parallel_tool_calls.is_some() || g.strict_tools.is_some())
    {
        return Err(unsupported());
    }
    if let Some(strict) = g.strict_tools {
        for tool in body["tools"].as_array_mut().ok_or_else(unsupported)? {
            if api == Api::Chat {
                tool["function"]["strict"] = json!(strict);
            } else {
                tool["strict"] = json!(strict);
            }
        }
    }
    if let Some(choice) = &g.tool_choice {
        if api == Api::Messages
            && matches!(choice, ToolChoice::Named(_) | ToolChoice::Required)
            && matches!(
                body["thinking"]["type"].as_str(),
                Some("enabled" | "adaptive")
            )
        {
            return Err(unsupported());
        }
        if let ToolChoice::Named(name) = choice {
            if name.is_empty() || !tools.iter().any(|t| &t.name == name) {
                return Err(unsupported());
            }
        }
        body["tool_choice"] = match (api, choice) {
            (Api::Messages, ToolChoice::Auto) => json!({"type":"auto"}),
            (Api::Messages, ToolChoice::None) => json!({"type":"none"}),
            (Api::Messages, ToolChoice::Required) => json!({"type":"any"}),
            (Api::Messages, ToolChoice::Named(name)) => json!({"type":"tool","name":name}),
            (Api::Responses, ToolChoice::Named(name)) => json!({"type":"function","name":name}),
            (Api::Chat, ToolChoice::Named(name)) => {
                json!({"type":"function","function":{"name":name}})
            }
            (_, ToolChoice::Auto) => json!("auto"),
            (_, ToolChoice::None) => json!("none"),
            (_, ToolChoice::Required) => json!("required"),
            _ => return Err(unsupported()),
        };
    }
    if let Some(parallel) = g.parallel_tool_calls {
        if api == Api::Messages {
            if g.tool_choice == Some(ToolChoice::None) {
                return Err(unsupported());
            }
            if g.tool_choice.is_none() {
                body["tool_choice"] = json!({"type":"auto"});
            }
            body["tool_choice"]["disable_parallel_tool_use"] = json!(!parallel);
        } else {
            body["parallel_tool_calls"] = json!(parallel);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchest_protocol::GenerationOptions;

    #[test]
    fn explicit_choices_are_dialect_specific() {
        let tools = [ToolDef {
            name: "lookup".into(),
            description: String::new(),
            input_schema: json!({}),
        }];
        for (choice, openai, claude) in [
            (ToolChoice::None, "none", "none"),
            (ToolChoice::Auto, "auto", "auto"),
            (ToolChoice::Required, "required", "any"),
        ] {
            for api in [Api::Chat, Api::Responses, Api::Messages] {
                let mut body = json!({});
                let opts = RequestOptions {
                    generation: Some(Box::new(GenerationOptions {
                        tool_choice: Some(choice.clone()),
                        ..Default::default()
                    })),
                    ..Default::default()
                };
                apply(api, &opts, &tools, &mut body).unwrap();
                if api == Api::Messages {
                    assert_eq!(body["tool_choice"], json!({"type":claude}));
                } else {
                    assert_eq!(body["tool_choice"], openai);
                }
                assert!(apply(api, &opts, &[], &mut body).is_err());
            }
        }
    }
}
