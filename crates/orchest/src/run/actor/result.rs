//! Request shaping and root result acceptance are separate contracts. An
//! adapter can ignore a format, so never rely on the provider for validation.
use super::{turn::NoExternalRefs, AgentConfig, StopReason};
use orchest_protocol::{parse_unique_json, OutputSchema, ResponseFormat};
use serde_json::Value;

pub(super) fn prepare(config: &mut AgentConfig) -> Result<jsonschema::Validator, &'static str> {
    let schema = config
        .runtime
        .result_schema
        .as_ref()
        .ok_or("missing result schema")?;
    if !schema.is_object()
        || schema.get("type").is_some_and(|ty| {
            ty != "object"
                && !ty
                    .as_array()
                    .is_some_and(|types| types.iter().any(|t| t == "object"))
        })
    {
        return Err("invalid result schema");
    }
    let options = &mut config.model.options;
    if options.response_format != ResponseFormat::Text {
        return Err("conflicting result formats");
    }
    let generation = options.generation.get_or_insert_with(Default::default);
    if generation
        .output_schema
        .as_ref()
        .is_some_and(|output| output.schema != *schema)
    {
        return Err("conflicting result schemas");
    }
    let validator = jsonschema::options()
        .with_retriever(NoExternalRefs)
        .build(schema)
        .map_err(|_| "invalid result schema")?;
    generation
        .output_schema
        .get_or_insert_with(|| OutputSchema {
            name: "result".into(),
            schema: schema.clone(),
        });
    Ok(validator)
}

pub(super) fn accept(
    schema: &jsonschema::Validator,
    stop: &StopReason,
    text: &str,
) -> Option<Value> {
    if *stop != StopReason::EndTurn {
        return None;
    }
    let value = parse_unique_json(text).ok()?;
    (value.is_object() && schema.is_valid(&value)).then_some(value)
}
