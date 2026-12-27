use super::{AgentRunState, StopReason, ToolCall};
use orchest_protocol::{GenerationOptions, ToolChoice};
use serde_json::Value;
use std::collections::HashSet;

pub(super) struct NoExternalRefs;

impl jsonschema::Retrieve for NoExternalRefs {
    fn retrieve(
        &self,
        _: &jsonschema::Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        Err("external schema references are disabled".into())
    }
}

pub(super) fn accepts_input(schema: &Value, input: &Value) -> bool {
    if !input.is_object() {
        return false;
    }
    // Existing tools use null to declare no constraints beyond object input.
    schema.is_null()
        || jsonschema::options()
            .with_retriever(NoExternalRefs)
            .build(schema)
            .is_ok_and(|validator| validator.is_valid(input))
}

fn matches_request(options: &GenerationOptions, calls: &[ToolCall]) -> bool {
    if options.parallel_tool_calls == Some(false) && calls.len() > 1 {
        return false;
    }
    match &options.tool_choice {
        None | Some(ToolChoice::Auto) => true,
        Some(ToolChoice::None) => calls.is_empty(),
        Some(ToolChoice::Required) => !calls.is_empty(),
        Some(ToolChoice::Named(name)) => {
            !calls.is_empty() && calls.iter().all(|call| call.name == *name)
        }
        _ => false,
    }
}

pub(super) fn valid(state: &AgentRunState, stop: &StopReason, calls: &[ToolCall]) -> bool {
    if (*stop == StopReason::ToolUse) == calls.is_empty() {
        return false;
    }
    if state.config.runtime.result_schema.is_some()
        && state.tool_defs.is_empty()
        && !calls.is_empty()
    {
        return false;
    }
    if let Some(options) = state.config.model.options.generation.as_deref() {
        if !matches_request(options, calls) {
            return false;
        }
    }
    let mut ids = HashSet::new();
    for call in calls {
        if call.id.trim().is_empty()
            || call.name.trim().is_empty()
            || !call.input.is_object()
            || !ids.insert(&call.id)
        {
            return false;
        }
        // A single unavailable tool gets its existing recoverable tool result.
        // A mixed batch must fail before even its first executable sibling.
        let Some(tool) = state.registry.get(&call.name) else {
            return calls.len() == 1;
        };
        if super::deferred_tool_exposure_error(state, &call.name).is_some() {
            return calls.len() == 1;
        }
        if !accepts_input(tool.input_schema(), &call.input) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn choice_constrains_every_call_and_empty_turns() {
        let call = |name: &str| ToolCall {
            id: name.into(),
            name: name.into(),
            input: json!({}),
        };
        let mut options = GenerationOptions {
            tool_choice: Some(ToolChoice::Named("a".into())),
            ..Default::default()
        };
        assert!(matches_request(&options, &[call("a")]));
        assert!(!matches_request(&options, &[call("a"), call("b")]));
        assert!(!matches_request(&options, &[]));
        options.tool_choice = Some(ToolChoice::Required);
        assert!(!matches_request(&options, &[]));
        assert!(matches_request(&options, &[call("b")]));
        options.parallel_tool_calls = Some(false);
        assert!(!matches_request(&options, &[call("a"), call("b")]));
    }

    #[test]
    fn absent_schema_still_requires_an_object() {
        assert!(accepts_input(&Value::Null, &json!({})));
        assert!(!accepts_input(&Value::Null, &json!([])));
        assert!(!accepts_input(&json!({"type":"unknown"}), &json!({})));
    }

    #[test]
    fn resolves_only_local_schema_references() {
        let schema = json!({"$defs":{"n":{"type":"integer","minimum":1}},"required":["items"],"properties":{"items":{"type":"array","items":{"$ref":"#/$defs/n"}}},"additionalProperties":false});
        assert!(accepts_input(&schema, &json!({"items":[1,2]})));
        assert!(!accepts_input(&schema, &json!({"items":[1,0]})));
        assert!(!accepts_input(&schema, &json!({"items":[],"extra":1})));
        assert!(!accepts_input(
            &json!({"$ref":"https://invalid.example/schema"}),
            &json!({})
        ));
    }
}
