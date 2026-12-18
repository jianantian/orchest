//! Stateless Responses. Replay encrypted reasoning with the assistant history.
use crate::{
    protocol::{Protocol, ProviderProfile, ResolvedModel},
    reasoning::{qualified, streaming_plan, Wire},
    ChatModelFacts, ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError,
    ModelResponse, RequestOptions, ResponseFormat, Role, StreamEvent, ToolDef,
};
use async_trait::async_trait;
use orchest_provider_core::registry::ProviderConfig;
use serde_json::{json, Value};
use tokio::sync::mpsc;

pub(crate) const ENDPOINT: &str = "https://api.openai.com/v1/responses";

pub(crate) fn url(value: Option<&str>) -> Result<String, ModelError> {
    let base = value
        .map(str::to_owned)
        .or_else(|| std::env::var("OPENAI_API_URL").ok())
        .or_else(|| std::env::var("OPENAI_BASE_URL").ok())
        .unwrap_or_else(|| ENDPOINT.into());
    match base.trim().trim_end_matches('/') {
        "https://api.openai.com" | "https://api.openai.com/v1" | ENDPOINT => Ok(ENDPOINT.into()),
        _ => Err(ModelError::internal(
            "Responses requires the official OpenAI endpoint",
            "invalid_api_url",
        )),
    }
}

struct Adapter {
    endpoint: String,
    key: String,
    model: String,
    max_tokens: Option<u32>,
    facts: ChatModelFacts,
    caps: ModelCapabilities,
}

pub(super) fn build(
    config: &ProviderConfig,
    cx: &ResolvedModel<'_>,
    key: String,
) -> Result<Box<dyn ModelAdapter>, ModelError> {
    let endpoint = url(config.api_url.as_deref())?;
    if !qualified(cx.model) {
        return Err(ModelError::internal(
            "Unverified Responses model",
            "unsupported_model",
        ));
    }
    let (_, catalog) = crate::catalog::deployment_model(
        "openai",
        Protocol::Chat,
        crate::defaults::openai::API_URL,
        cx.model,
    );
    let facts = cx.facts.with_catalog(catalog);
    facts.check_output(config.max_tokens)?;
    let mut caps = super::OPENAI_PROFILE.capabilities(&ResolvedModel {
        catalog,
        direct: true,
        facts: &facts,
        ..*cx
    });
    caps.reasoning.efforts = streaming_plan(cx.model, true, false, None)?.exact_levels;
    caps.reasoning.replay_metadata_required = true;
    Ok(Box::new(Adapter {
        endpoint,
        key,
        model: cx.model.into(),
        max_tokens: config.max_tokens,
        facts,
        caps,
    }))
}

fn input(messages: &[Message]) -> Result<Vec<Value>, ModelError> {
    let mut items = Vec::new();
    let mut pending = std::collections::HashSet::new();
    for msg in messages {
        for block in &msg.content {
            let item = match (msg.role, block) {
                (
                    role @ (Role::System | Role::Assistant | Role::User),
                    ContentBlock::Text(text),
                ) => json!({"role":role,"content":text}),
                (
                    Role::Assistant,
                    ContentBlock::Thinking {
                        provider_details: Some(v),
                        ..
                    },
                ) if v["type"] == "reasoning" && v["encrypted_content"].is_string() => {
                    json!({"type":"reasoning","summary":v["summary"],"encrypted_content":v["encrypted_content"]})
                }
                (Role::Assistant, ContentBlock::ToolUse { id, name, input })
                    if pending.insert(id) =>
                {
                    json!({"type":"function_call","call_id":id,"name":name,"arguments":input.to_string()})
                }
                (
                    Role::Tool | Role::User,
                    ContentBlock::ToolResult {
                        tool_use_id,
                        content,
                    },
                ) if pending.remove(tool_use_id) => {
                    json!({"type":"function_call_output","call_id":tool_use_id,"output":content.as_str().map(str::to_owned).unwrap_or_else(||content.to_string())})
                }
                _ => {
                    return Err(ModelError::internal(
                        "Invalid Responses history or unsupported block",
                        "invalid_content",
                    ))
                }
            };
            items.push(item);
        }
    }
    if !pending.is_empty() {
        return Err(ModelError::internal(
            "Missing function output",
            "missing_tool_result",
        ));
    }
    Ok(items)
}

impl Adapter {
    fn request(
        &self,
        messages: &[Message],
        tools: &[ToolDef],
        opts: &RequestOptions,
    ) -> Result<Value, ModelError> {
        let plan = streaming_plan(&self.model, true, !tools.is_empty(), Some(opts.thinking))?;
        if opts.thinking_budget_tokens.is_some() || opts.cache_policy == crate::CachePolicy::Long {
            return Err(ModelError::internal(
                "Unsupported Responses budget or cache policy",
                "unsupported_option",
            ));
        }
        let mut body = json!({
            "model": self.model,
            "stream": true,
            "store": false,
            "include": ["reasoning.encrypted_content"],
            "input": input(messages)?
        });
        if !tools.is_empty() {
            body["tools"] = Value::Array(
                tools
                    .iter()
                    .map(|tool| {
                        json!({
                            "type": "function",
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.input_schema,
                            "strict": false
                        })
                    })
                    .collect(),
            );
        }
        match plan.wire {
            Wire::Disabled => body["reasoning"] = json!({"effort":"none"}),
            Wire::Effort(e) => body["reasoning"] = json!({"effort":e}),
            Wire::Omitted => {}
        }
        let limit = opts.max_tokens.or(self.max_tokens);
        self.facts.check_output(limit)?;
        if let Some(n) = limit {
            body["max_output_tokens"] = json!(n);
        }
        if let Some(t) = opts.temperature {
            body["temperature"] = json!(t);
        }
        if let Some(p) = opts.top_p {
            body["top_p"] = json!(p);
        }
        if let Some(t) = &opts.service_tier {
            body["service_tier"] = json!(t);
        }
        if opts.response_format == ResponseFormat::JsonObject {
            body["text"] = json!({"format":{"type":"json_object"}});
        }
        Ok(body)
    }
}

#[async_trait]
impl ModelAdapter for Adapter {
    fn provider_name(&self) -> &str {
        "openai"
    }
    fn model_name(&self) -> &str {
        &self.model
    }
    fn capabilities(&self) -> ModelCapabilities {
        self.caps.clone()
    }
    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDef],
        opts: &RequestOptions,
        tx: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let body = self.request(messages, tools, opts)?;
        let start = std::time::Instant::now();
        let result = async {
            let response = crate::http::shared_client()
                .post(&self.endpoint)
                .bearer_auth(&self.key)
                .json(&body)
                .send()
                .await
                .map_err(|_| ModelError::internal("Responses request failed", "request_failed"))?;
            if !response.status().is_success() {
                let status = response.status().as_u16();
                let mut err =
                    ModelError::internal(format!("Responses HTTP {status}"), status.to_string());
                err.status = Some(status);
                return Err(err);
            }
            super::stream::parse(response, tx.as_ref()).await
        }
        .await;
        let mut result = result.map_err(|mut e| {
            crate::telemetry::record_model_error("openai", &self.model, start.elapsed());
            e.provider = Some("openai".into());
            e
        })?;
        result.usage.cost_usd = self.facts.cost_usd(&result.usage);
        let elapsed = start.elapsed();
        crate::telemetry::record_model_success(
            "openai",
            &self.model,
            elapsed,
            result.usage.input_tokens,
            result.usage.output_tokens,
            None,
            Some(elapsed),
        );
        if let Some(tx) = tx {
            let _ = tx
                .send(StreamEvent::Done {
                    usage: result.usage.clone(),
                })
                .await;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests;
