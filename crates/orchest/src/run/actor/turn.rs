use super::{AgentRunState, StopReason, ToolCall};
use crate::events::{ToolBatchFailure, ToolBatchRejection as Reason};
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

// Only schema-owned structural names are safe. In particular, never expose
// instance_path (which can include arbitrary keys), patterns, URLs or messages.
fn schema_path(schema: &Value, path: &str) -> Option<String> {
    if path.is_empty() || path.len() > 256 || path.contains("/patternProperties/") {
        return None;
    }
    schema.pointer(path)?;
    path.strip_prefix('/')?
        .split('/')
        .all(|part| {
            !part.is_empty()
                && part.len() <= 64
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'$'))
        })
        .then(|| path.to_owned())
}

fn check_input(schema: &Value, input: &Value) -> Result<(), (Reason, Option<String>)> {
    if !input.is_object() {
        return Err((Reason::InvalidArguments, None));
    }
    // Existing tools use null to declare no constraints beyond object input.
    if schema.is_null() {
        return Ok(());
    }
    let validator = jsonschema::options()
        .with_retriever(NoExternalRefs)
        .build(schema)
        .map_err(|_| (Reason::InvalidSchema, None))?;
    validator.validate(input).map_err(|error| {
        (
            Reason::InvalidArguments,
            schema_path(schema, error.schema_path.as_str()),
        )
    })
}

pub(super) fn accepts_input(schema: &Value, input: &Value) -> bool {
    check_input(schema, input).is_ok()
}

fn check_request(
    options: &GenerationOptions,
    calls: &[ToolCall],
) -> Result<(), (Reason, Option<usize>)> {
    if options.parallel_tool_calls == Some(false) && calls.len() > 1 {
        return Err((Reason::ParallelNotAllowed, Some(1)));
    }
    let mismatch = |index| Err((Reason::ToolChoiceMismatch, index));
    match &options.tool_choice {
        None | Some(ToolChoice::Auto) => Ok(()),
        Some(ToolChoice::None) if calls.is_empty() => Ok(()),
        Some(ToolChoice::None) => mismatch(Some(0)),
        Some(ToolChoice::Required) if !calls.is_empty() => Ok(()),
        Some(ToolChoice::Named(name)) if !calls.is_empty() => {
            match calls.iter().position(|call| call.name != *name) {
                Some(index) => mismatch(Some(index)),
                None => Ok(()),
            }
        }
        _ => mismatch(None),
    }
}

pub(super) fn validate(
    state: &AgentRunState,
    stop: &StopReason,
    calls: &[ToolCall],
) -> Result<(), ToolBatchFailure> {
    let exposed = |call: &ToolCall| {
        state
            .registry
            .get(&call.name)
            .filter(|_| super::deferred_tool_exposure_error(state, &call.name).is_none())
    };
    let reject = |category, call_index: Option<usize>, schema_path| ToolBatchFailure {
        category,
        call_index,
        schema_path,
        executed: false,
        tool: call_index
            .and_then(|i| calls.get(i))
            .and_then(exposed)
            .map(|tool| tool.name().to_owned()),
    };
    if (*stop == StopReason::ToolUse) == calls.is_empty() {
        return Err(reject(Reason::StopReasonMismatch, None, None));
    }
    if state.config.runtime.result_schema.is_some()
        && state.tool_defs.is_empty()
        && !calls.is_empty()
    {
        return Err(reject(Reason::ToolChoiceMismatch, Some(0), None));
    }
    if let Some(options) = state.config.model.options.generation.as_deref() {
        check_request(options, calls).map_err(|(reason, index)| reject(reason, index, None))?;
    }
    let mut ids = HashSet::new();
    for (i, call) in calls.iter().enumerate() {
        let fail = |reason| reject(reason, Some(i), None);
        if call.id.trim().is_empty() {
            return Err(fail(Reason::MissingId));
        }
        if call.name.trim().is_empty() {
            return Err(fail(Reason::MissingName));
        }
        if !call.input.is_object() {
            return Err(fail(Reason::InvalidArguments));
        }
        if !ids.insert(&call.id) {
            return Err(fail(Reason::DuplicateId));
        }
        // A single unavailable tool gets its existing recoverable tool result.
        // A mixed batch must fail before even its first executable sibling.
        let Some(tool) = exposed(call) else {
            return if calls.len() == 1 {
                Ok(())
            } else {
                Err(fail(Reason::UnavailableTool))
            };
        };
        check_input(tool.input_schema(), &call.input)
            .map_err(|(reason, path)| reject(reason, Some(i), path))?;
    }
    Ok(())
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
        assert!(check_request(&options, &[call("a")]).is_ok());
        assert_eq!(
            check_request(&options, &[call("a"), call("b")]),
            Err((Reason::ToolChoiceMismatch, Some(1)))
        );
        assert!(check_request(&options, &[]).is_err());
        options.tool_choice = Some(ToolChoice::Required);
        assert!(check_request(&options, &[]).is_err());
        assert!(check_request(&options, &[call("b")]).is_ok());
        options.parallel_tool_calls = Some(false);
        assert_eq!(
            check_request(&options, &[call("a"), call("b")]),
            Err((Reason::ParallelNotAllowed, Some(1)))
        );
    }

    #[test]
    fn unsafe_paths_and_invalid_schemas_never_echo_inputs() {
        let pattern = json!({"patternProperties":{"sensitive":{"type":"integer"}}});
        assert_eq!(
            check_input(&pattern, &json!({"sensitive":"value"})),
            Err((Reason::InvalidArguments, None))
        );
        let schema = json!({"properties":{"sensitive/key":{"type":"integer"}}});
        assert_eq!(
            check_input(&schema, &json!({"sensitive/key":"value"})),
            Err((Reason::InvalidArguments, None))
        );
        assert_eq!(
            check_input(&json!({"type":"sensitive"}), &json!({})),
            Err((Reason::InvalidSchema, None))
        );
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
