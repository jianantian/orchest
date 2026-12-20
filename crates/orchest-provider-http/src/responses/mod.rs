//! Stateless Responses. Replay encrypted reasoning with the assistant history.
use crate::{
    ChatModelFacts, ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError,
    ModelResponse, RequestOptions, ResponseFormat, Role, StreamEvent, ThinkingLevel, ToolDef,
};
use async_trait::async_trait;

use serde_json::{json, Value};
use tokio::sync::mpsc;

mod stream;

struct Adapter {
    provider: &'static str,
    target: crate::routing::Target,
    model: String,
    max_tokens: Option<u32>,
    facts: ChatModelFacts,
    caps: ModelCapabilities,
}

pub(crate) fn build(
    cx: &crate::protocol::ResolvedModel<'_>,
    max_tokens: Option<u32>,
    target: crate::routing::Target,
    facts: ChatModelFacts,
    caps: ModelCapabilities,
) -> Result<Box<dyn ModelAdapter>, ModelError> {
    facts.check_output(max_tokens)?;
    Ok(Box::new(Adapter {
        provider: cx.provider.name,
        model: cx.model.into(),
        max_tokens,
        target,
        facts,
        caps,
    }))
}

fn input(messages: &[Message]) -> Result<Vec<Value>, ModelError> {
    let mut items = Vec::new();
    let mut pending = std::collections::HashSet::new();
    for msg in messages {
        let mut phase = None;
        for block in &msg.content {
            if let (Role::Assistant, ContentBlock::AssistantPhase(value)) = (msg.role, block) {
                if !matches!(value.as_str(), "commentary" | "final_answer") {
                    return Err(ModelError::internal(
                        "Invalid assistant phase",
                        "invalid_content",
                    ));
                }
                phase = Some(value);
                continue;
            }
            let item = match (msg.role, block) {
                (
                    role @ (Role::System | Role::Assistant | Role::User),
                    ContentBlock::Text(text),
                ) => {
                    let mut value = json!({"role":role,"content":text});
                    if let Some(label) = phase.take() {
                        value["phase"] = json!(label);
                    }
                    value
                }
                (
                    Role::Assistant,
                    ContentBlock::Thinking {
                        provider_details: Some(v),
                        ..
                    },
                ) if v["type"] == "reasoning" && v["encrypted_content"].is_string() => {
                    json!({"type":"reasoning","summary":v["summary"],"encrypted_content":v["encrypted_content"]})
                }
                (Role::User, ContentBlock::Image { source, detail }) => {
                    let url = match source {
                        crate::MediaSource::Url { url } => url.clone(),
                        crate::MediaSource::Base64 { media_type, data } => {
                            format!("data:{media_type};base64,{data}")
                        }
                        _ => {
                            return Err(ModelError::internal(
                                "Invalid image source",
                                "invalid_content",
                            ))
                        }
                    };
                    json!({"role":"user","content":[{"type":"input_image","image_url":url,"detail":detail.as_deref().unwrap_or("auto")}]})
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
        if opts.thinking != ThinkingLevel::Off
            && !self.caps.reasoning.efforts.contains(&opts.thinking)
        {
            return Err(ModelError::internal(
                "Unsupported Responses effort",
                "unsupported_tool_reasoning",
            ));
        }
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
        if opts.thinking != ThinkingLevel::Off {
            body["reasoning"] = json!({"effort":crate::reasoning::name(opts.thinking)});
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
        crate::generation::apply(crate::routing::Api::Responses, opts, tools, &mut body)?;
        Ok(body)
    }
}

#[async_trait]
impl ModelAdapter for Adapter {
    fn provider_name(&self) -> &str {
        self.provider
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
            let response =
                self.target.post().json(&body).send().await.map_err(|_| {
                    ModelError::internal("Responses request failed", "request_failed")
                })?;
            if !response.status().is_success() {
                let status = response.status().as_u16();
                let mut err =
                    ModelError::internal(format!("Responses HTTP {status}"), status.to_string());
                err.status = Some(status);
                err.retry_after_secs = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok()?.parse().ok());
                return Err(err);
            }
            stream::parse(response, tx.as_ref()).await
        }
        .await;
        let mut result = result.map_err(|mut e| {
            crate::telemetry::record_model_error(self.provider, &self.model, start.elapsed());
            e.provider = Some(self.provider.into());
            e
        })?;
        result.usage.cost_usd = self.facts.cost_usd(&result.usage);
        let elapsed = start.elapsed();
        crate::telemetry::record_model_success(
            self.provider,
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
