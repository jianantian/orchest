//! The shared Anthropic-Messages protocol core (ADR-0002 Phase 3).
//!
//! One `MessagesAdapter` serves every Messages provider (Anthropic, Minimax).
//! The canonical envelope (system field, message/content mapping, the
//! `thinking: {type, display}` + `output_config` dialect, cache control, sampling,
//! SSE decode) lives here; per-provider divergence rides on the
//! `ProviderProfile` attached to the entry — role mapping (`messages_wire_role`),
//! multimodal content encoding (`encode_multimodal_block`), adaptive-thinking
//! detection (`messages_supports_adaptive`), auth headers (`messages_auth_headers`),
//! and `capabilities`. There are **no provider-name conditionals** in this core.

pub(crate) mod response;

use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use orchest_protocol::ProtocolError;
use orchest_provider_core::registry::ProviderConfig;

use crate::catalog::LlmModelEntry;
use crate::protocol::{
    Protocol, ProviderEntry, ProviderProfile, ResolvedModel, CANONICAL_MESSAGES,
};
use crate::{
    telemetry, CachePolicy, ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError,
    ModelResponse, OptionAdjustment, RequestOptions, ResponseFormat, Role, StreamEvent,
    ThinkingLevel, ToolDef, UpstreamErrorDetail,
};

use response::consume_event_stream;

/// How a deployment translates an effort request to Messages thinking fields.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThinkingPolicy {
    Profile,
    /// An explicit token budget selects manual thinking. Effort alone does not.
    AdaptiveUnlessBudget,
    /// Preflight already selected an adaptive route. Off omits thinking.
    Routed,
    EnabledWithEffort,
}

/// The shared Messages adapter.
pub struct MessagesAdapter {
    target: crate::routing::Target,
    model: String,
    max_tokens: Option<u32>,
    direct: bool,
    facts: crate::ChatModelFacts,
    entry: &'static ProviderEntry,
    catalog: Option<&'static LlmModelEntry>,
    thinking_policy: ThinkingPolicy,
    profile: &'static dyn ProviderProfile,
}

impl std::fmt::Debug for MessagesAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessagesAdapter")
            .field("provider", &self.entry.name)
            .field("model", &self.model)
            .field("max_tokens", &self.max_tokens)
            .finish()
    }
}

impl MessagesAdapter {
    /// Build the Messages adapter for `resolved` provider/model. `api_url` is the
    /// already-resolved complete endpoint.
    #[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (workspace convention)
    pub fn build(
        config: &ProviderConfig,
        resolved: &ResolvedModel<'_>,
        api_key: String,
        api_url: String,
        thinking_policy: ThinkingPolicy,
    ) -> Result<Box<dyn ModelAdapter>, ProtocolError> {
        let profile = resolved
            .provider
            .profile_for(Protocol::Messages)
            .unwrap_or(&CANONICAL_MESSAGES);
        let (direct, catalog) = crate::catalog::deployment_model(
            &config.provider,
            resolved.protocol,
            &api_url,
            resolved.model,
        );
        let facts = resolved.facts.with_catalog(catalog);
        facts
            .check_output(config.max_tokens)
            .map_err(ProtocolError::from)?;
        Ok(Box::new(MessagesAdapter {
            target: crate::routing::Target::shared(
                api_url,
                profile.messages_auth_headers(
                    &ResolvedModel {
                        direct,
                        catalog,
                        facts: &facts,
                        ..*resolved
                    },
                    &api_key,
                ),
            ),
            model: resolved.model.to_string(),
            max_tokens: config.max_tokens,
            direct,
            facts,
            entry: resolved.provider,
            catalog,
            thinking_policy,
            profile,
        }))
    }

    pub(crate) fn routed(
        cx: &ResolvedModel<'_>,
        target: crate::routing::Target,
        declared: bool,
    ) -> Self {
        Self {
            target,
            model: cx.model.into(),
            max_tokens: None,
            direct: cx.direct,
            facts: cx.facts.clone(),
            entry: cx.provider,
            catalog: cx.catalog,
            thinking_policy: if declared {
                ThinkingPolicy::EnabledWithEffort
            } else {
                ThinkingPolicy::Routed
            },
            profile: &crate::providers::anthropic::ANTHROPIC_PROFILE,
        }
    }
    fn uses_adaptive(&self, options: &RequestOptions) -> bool {
        match self.thinking_policy {
            ThinkingPolicy::Profile => self.profile.messages_supports_adaptive(&self.cx()),
            ThinkingPolicy::AdaptiveUnlessBudget => options.thinking_budget_tokens.is_none(),
            ThinkingPolicy::Routed => true,
            ThinkingPolicy::EnabledWithEffort => false,
        }
    }

    fn cx(&self) -> ResolvedModel<'_> {
        ResolvedModel {
            provider: self.entry,
            protocol: Protocol::Messages,
            model: &self.model,
            catalog: self.catalog,
            direct: self.direct,
            facts: &self.facts,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(provider: &str, model: &str, api_url: &str, max_tokens: u32) -> Self {
        let entry = crate::protocol::provider_entry(provider).expect("provider entry");
        let profile = entry
            .profile_for(Protocol::Messages)
            .unwrap_or(&CANONICAL_MESSAGES);
        let mut adapter = MessagesAdapter {
            target: crate::routing::Target::shared(api_url.into(), vec![]),
            model: model.to_string(),
            max_tokens: Some(max_tokens),
            direct: true,
            facts: crate::ChatModelFacts::default().with_catalog(crate::catalog::find_model(model)),
            entry,
            catalog: crate::catalog::find_model(model),
            thinking_policy: ThinkingPolicy::Profile,
            profile,
        };
        adapter.target = crate::routing::Target::shared(
            api_url.into(),
            profile.messages_auth_headers(&adapter.cx(), "test-key"),
        );
        adapter
    }

    fn content_blocks(
        &self,
        cx: &ResolvedModel<'_>,
        blocks: &[ContentBlock],
        adjustments: &mut Vec<OptionAdjustment>,
    ) -> Vec<Value> {
        let mut content: Vec<Value> = Vec::with_capacity(blocks.len());
        for block in blocks {
            match block {
                ContentBlock::Text(t) => content.push(json!({"type": "text", "text": t})),
                ContentBlock::Thinking {
                    provider_details: Some(v),
                    ..
                } if v["type"] == "redacted_thinking" && v["data"].is_string() => {
                    content.push(json!({"type":"redacted_thinking","data":v["data"]}));
                }
                ContentBlock::Thinking {
                    text, signature, ..
                } => {
                    let mut obj = json!({"type": "thinking"});
                    if let Some(t) = text {
                        obj["thinking"] = json!(t);
                    }
                    if let Some(s) = signature {
                        obj["signature"] = json!(s);
                    }
                    content.push(obj);
                }
                ContentBlock::ToolUse { id, name, input } => content.push(json!({
                    "type": "tool_use", "id": id, "name": name, "input": input
                })),
                ContentBlock::ToolResult {
                    tool_use_id,
                    content: tr,
                } => content.push(json!({
                    "type": "tool_result", "tool_use_id": tool_use_id,
                    "content": normalize_tool_result_content(tr)
                })),
                // Multimodal blocks are the profile's content-encoding deviation.
                // Block kinds added to the protocol later (`ContentBlock` is
                // `#[non_exhaustive]`) take the same path, so the profile drops
                // them visibly with an adjustment.
                _ => {
                    if let Some(v) = self.profile.encode_multimodal_block(cx, block, adjustments) {
                        content.push(v);
                    }
                }
            }
        }
        content
    }

    fn build_request_body(
        &self,
        options: &RequestOptions,
        messages: &[Message],
        tools: &[ToolDef],
    ) -> Result<(Value, Vec<OptionAdjustment>), ModelError> {
        let cx = self.cx();
        let mut system_parts = Vec::new();
        let mut api_messages = Vec::new();
        let mut adjustments = Vec::new();

        for msg in messages {
            if msg.role == Role::System {
                for block in &msg.content {
                    if let ContentBlock::Text(t) = block {
                        system_parts.push(t.clone());
                    }
                }
                continue;
            }
            let api_role = self
                .profile
                .messages_wire_role(&cx, &msg.role, &mut adjustments);
            let mut content = self.content_blocks(&cx, &msg.content, &mut adjustments);
            if api_role == "user" {
                content.sort_by_key(|block| block["type"] != "tool_result");
            }
            api_messages.push(json!({"role": api_role, "content": content}));
        }

        // Messages requires max_tokens even when the deployment limit is unknown.
        let effective_max_tokens = options.max_tokens.or(self.max_tokens).unwrap_or_else(|| {
            crate::defaults::MAX_TOKENS.min(self.facts.max_output_tokens.unwrap_or(u32::MAX))
        });
        self.facts.check_output(Some(effective_max_tokens))?;
        let mut body = json!({
            "model": self.model,
            "max_tokens": effective_max_tokens,
            "messages": api_messages,
            "stream": true,
        });
        if !system_parts.is_empty() {
            body["system"] = json!(system_parts.join("\n\n"));
        }
        if !tools.is_empty() {
            body["tools"] = json!(tools
                .iter()
                .map(|t| json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.input_schema,
                }))
                .collect::<Vec<_>>());
        }

        match options.thinking {
            level if self.thinking_policy == ThinkingPolicy::EnabledWithEffort => {
                crate::reasoning::apply_effort(
                    &mut body,
                    crate::protocol::Protocol::Messages,
                    level,
                );
            }
            ThinkingLevel::Off if self.thinking_policy == ThinkingPolicy::Routed => {}
            ThinkingLevel::Off | ThinkingLevel::Disabled => {
                body["thinking"] = json!({"type": "disabled"});
            }
            level => {
                let display = if options.include_thinking {
                    "summarized"
                } else {
                    "omitted"
                };
                if self.uses_adaptive(options) {
                    let effort = match level {
                        ThinkingLevel::Minimal | ThinkingLevel::Low => "low",
                        ThinkingLevel::Medium => "medium",
                        ThinkingLevel::High => "high",
                        ThinkingLevel::XHigh => "xhigh",
                        ThinkingLevel::Max => "max",
                        ThinkingLevel::Off => unreachable!(),
                        // Levels added to the protocol later map to the middle.
                        _ => "medium",
                    };
                    body["thinking"] = json!({"type": "adaptive"});
                    body["thinking"]["display"] = json!(display);
                    body["output_config"] = json!({"effort": effort});
                    if options.thinking_budget_tokens.is_some() {
                        adjustments.push(OptionAdjustment {
                            option: "thinking_budget_tokens".into(),
                            requested: json!(options.thinking_budget_tokens),
                            applied: json!(null),
                            reason: "unsupported_in_adaptive_thinking".into(),
                        });
                    }
                } else {
                    let budget = options.thinking_budget_tokens.unwrap_or(match level {
                        ThinkingLevel::Minimal => 1024,
                        ThinkingLevel::Low => 4096,
                        ThinkingLevel::Medium => 10240,
                        ThinkingLevel::High => 32768,
                        ThinkingLevel::XHigh => 65536,
                        ThinkingLevel::Max => effective_max_tokens,
                        ThinkingLevel::Off => unreachable!(),
                        // Levels added to the protocol later map to the middle.
                        _ => 10240,
                    });
                    body["thinking"] = json!({"type": "enabled", "budget_tokens": budget});
                    body["thinking"]["display"] = json!(display);
                    // Anthropic requires max_tokens > budget_tokens; lift
                    // max_tokens to budget + completion budget instead of
                    // failing with a 400, and record the adjustment
                    // (polaris/observability: adjustments visible, never silent).
                    if budget >= effective_max_tokens {
                        // saturating_add: a pathological explicit budget near
                        // u32::MAX must not panic (debug) or wrap (release).
                        let raised =
                            budget.saturating_add(crate::defaults::THINKING_COMPLETION_BUDGET);
                        adjustments.push(OptionAdjustment {
                            option: "max_tokens".into(),
                            requested: json!(effective_max_tokens),
                            applied: json!(raised),
                            reason: "max_tokens_below_thinking_budget".into(),
                        });
                        self.facts.check_output(Some(raised))?;
                        body["max_tokens"] = json!(raised);
                    }
                }
            }
        }

        // Prompt-caching breakpoint. The Anthropic API documents both a
        // top-level `cache_control` (auto-applied to the last cacheable
        // block) and per-block markers; we emit a single explicit block-level
        // breakpoint for deterministic placement, and because
        // Anthropic-compatible endpoints (e.g. Minimax) document only the
        // block-level form. Placement: the last system block (block-array
        // form of `system`) when a system prompt is present, else the last
        // cacheable content block of the conversation. Thinking blocks carry
        // no `cache_control` in the API schema, so they are skipped.
        // `CachePolicy::None` emits no `cache_control` anywhere.
        let cache_control = match options.cache_policy {
            CachePolicy::Auto => Some(json!({"type": "ephemeral"})),
            CachePolicy::Long => Some(json!({"type": "ephemeral", "ttl": "1h"})),
            CachePolicy::None => None,
            // Policies added to the protocol later emit no provider marker.
            _ => None,
        };
        if let Some(cc) = cache_control {
            if !system_parts.is_empty() {
                body["system"] = json!([{
                    "type": "text",
                    "text": system_parts.join("\n\n"),
                    "cache_control": cc,
                }]);
            } else if let Some(msgs) = body["messages"].as_array_mut() {
                'outer: for msg in msgs.iter_mut().rev() {
                    if let Some(blocks) = msg["content"].as_array_mut() {
                        for block in blocks.iter_mut().rev() {
                            // Thinking blocks (incl. redacted) carry no
                            // `cache_control` per the API schema — skip to
                            // the next cacheable block.
                            if matches!(
                                block["type"].as_str(),
                                Some("thinking") | Some("redacted_thinking")
                            ) {
                                continue;
                            }
                            block["cache_control"] = cc.clone();
                            break 'outer;
                        }
                    }
                }
            }
        }
        if let Some(temp) = options.temperature {
            body["temperature"] = json!(temp);
        }
        if let Some(tp) = options.top_p {
            body["top_p"] = json!(tp);
        }

        // service_tier pass-through: a Messages-wire meta-option. Only present when
        // the caller sets it (Minimax gateway tiers); Anthropic callers leave it
        // None, so this stays byte-identical for Anthropic.
        if let Some(tier) = &options.service_tier {
            body["service_tier"] = json!(tier);
        }

        crate::generation::apply(crate::routing::Api::Messages, options, tools, &mut body)?;
        Ok((body, adjustments))
    }

    #[cfg(test)]
    pub(crate) fn request_body_for_test(
        &self,
        messages: &[Message],
        tools: &[ToolDef],
        options: &RequestOptions,
    ) -> (Value, Vec<OptionAdjustment>) {
        self.build_request_body(options, messages, tools)
            .expect("valid test request")
    }
}

/// Anthropic accepts `tool_result.content` only as a string or a list of
/// content blocks. Tool outputs are arbitrary JSON — the SDK's own
/// `load_skill` returns an object — so anything else flattens to its JSON
/// text here, at the protocol boundary, protecting every writer upstream.
fn normalize_tool_result_content(value: &Value) -> Value {
    match value {
        Value::String(_) | Value::Array(_) => value.clone(),
        other => Value::String(other.to_string()),
    }
}

#[async_trait]
impl ModelAdapter for MessagesAdapter {
    fn provider_name(&self) -> &str {
        self.entry.name
    }

    fn model_name(&self) -> &str {
        &self.model
    }

    fn capabilities(&self) -> ModelCapabilities {
        self.profile.capabilities(&self.cx())
    }

    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDef],
        options: &RequestOptions,
        tx: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        if !matches!(
            self.thinking_policy,
            ThinkingPolicy::Routed | ThinkingPolicy::EnabledWithEffort
        ) && options.thinking == ThinkingLevel::Disabled
        {
            return Err(ModelError::internal(
                "Explicit none unsupported",
                "unsupported_reasoning",
            ));
        }
        if options.response_format == ResponseFormat::JsonObject {
            return Err(ModelError::internal(
                "Messages protocol does not support json_object response format",
                "unsupported_response_format",
            ));
        }

        let provider = self.entry.name;
        let _span = telemetry::model_complete_span(provider, &self.model, tx.is_some());
        let (body, mut option_adjustments) = self.build_request_body(options, messages, tools)?;

        // thinking_budget under adaptive thinking is a hard error under Strict.
        if options.compatibility_policy == crate::CompatibilityPolicy::Strict
            && options.thinking_budget_tokens.is_some()
            && self.uses_adaptive(options)
            && !matches!(
                options.thinking,
                ThinkingLevel::Off | ThinkingLevel::Disabled
            )
        {
            return Err(ModelError::internal(
                "thinking_budget_tokens is not supported in adaptive thinking mode",
                "unsupported_thinking_budget",
            ));
        }

        let request = self.target.post().json(&body);
        let start = Instant::now();
        let response = request.send().await.map_err(|e| {
            telemetry::record_model_error(provider, &self.model, start.elapsed());
            if self.target.isolated() {
                return crate::failure::transport(e);
            }
            ModelError {
                message: e.to_string(),
                code: Some("request_failed".into()),
                provider: Some(provider.into()),
                status: None,
                retry_after_secs: None,
                upstream: None,
            }
        })?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            if self.target.isolated() {
                telemetry::record_model_error(provider, &self.model, start.elapsed());
                return Err(crate::failure::rejection(response).await);
            }
            let body_text = response.text().await.unwrap_or_default();
            let upstream_body: Option<Value> = serde_json::from_str(&body_text).ok();
            let (upstream_code, upstream_msg) = upstream_body
                .as_ref()
                .and_then(|b| b.get("error"))
                .map(|err| {
                    (
                        err.get("type").and_then(|v| v.as_str()).map(String::from),
                        err.get("message")
                            .and_then(|v| v.as_str())
                            .map(String::from),
                    )
                })
                .unwrap_or((None, None));
            telemetry::record_model_error(provider, &self.model, start.elapsed());
            return Err(ModelError {
                message: format!("API returned {status}: {body_text}"),
                code: Some(status.to_string()),
                provider: Some(provider.into()),
                status: Some(status),
                retry_after_secs: None,
                upstream: Some(Arc::new(UpstreamErrorDetail {
                    code: upstream_code,
                    message: upstream_msg,
                    body: upstream_body,
                })),
            });
        }

        let outcome = consume_event_stream(response.bytes_stream(), provider, tx.as_ref(), start)
            .await
            .map_err(|mut e| {
                telemetry::record_model_error(provider, &self.model, start.elapsed());
                e.provider.get_or_insert_with(|| provider.into());
                e
            })?;

        let mut usage = outcome.usage;
        option_adjustments.extend(self.profile.interpret_usage(
            &self.cx(),
            &Value::Null,
            &mut usage,
        ));

        usage.cost_usd = self.facts.cost_usd(&usage);
        if let Some(ref tx) = tx {
            let _ = tx
                .send(StreamEvent::Done {
                    usage: usage.clone(),
                })
                .await;
        }

        let duration = start.elapsed();
        telemetry::record_model_success(
            provider,
            &self.model,
            duration,
            usage.input_tokens,
            usage.output_tokens,
            outcome.first_token_latency,
            Some(duration),
        );

        Ok(ModelResponse {
            content: outcome.content,
            usage,
            stop_reason: outcome.stop_reason,
            option_adjustments,
        })
    }
}
