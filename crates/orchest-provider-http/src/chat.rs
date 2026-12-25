//! The shared Chat Completions protocol core (ADR-0002 Phase 3).
//!
//! One [`ChatAdapter`] serves every Chat provider (OpenAI, DeepSeek, Volcengine,
//! OpenRouter). The canonical envelope (message mapping, tool-call assembly, SSE
//! decode, `stream_options.include_usage`) lives here; every per-provider
//! divergence is carried as data/behavior on the [`ProviderProfile`] attached to
//! the resolved entry — there are **no provider-name conditionals** in this core.

mod routed;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use orchest_protocol::ProtocolError;
use orchest_provider_core::registry::ProviderConfig;

use crate::catalog::LlmModelEntry;
use crate::pricing::check_output_limit;
use crate::protocol::{
    normalize_chat_stop_reason, resolve_chat_content_preflight, resolve_chat_preflight,
    resolve_headers, ImageInputSupport, Protocol, ProviderEntry, ProviderProfile, ResolvedModel,
    CANONICAL_CHAT,
};
use crate::role_compat::{downgrade_minimax_role, CompatibleRole};
use crate::{
    telemetry, ContentBlock, MediaSource, Message, ModelAdapter, ModelCapabilities, ModelError,
    ModelResponse, OptionAdjustment, RequestOptions, ResponseFormat, StreamEvent, ThinkingLevel,
    ToolDef, UpstreamErrorDetail,
};

/// Stable kind label for a [`ContentBlock`], used in drop diagnostics.
fn content_block_kind(block: &ContentBlock) -> &'static str {
    match block {
        ContentBlock::Text(_) => "text",
        ContentBlock::Thinking { .. } => "thinking",
        ContentBlock::ToolUse { .. } => "tool_use",
        ContentBlock::ToolResult { .. } => "tool_result",
        ContentBlock::Image { .. } => "image",
        ContentBlock::Video { .. } => "video",
        ContentBlock::Audio { .. } => "audio",
        ContentBlock::MidConvSystem(_) => "mid_conv_system",
        _ => "unknown",
    }
}

/// The catalog's thinking-mode output cap, honored only when the deployment
/// has not explicitly overridden `max_output_tokens` facts. `output_override`
/// is captured **before** `with_catalog` merges, so an override whose value
/// equals the catalog default still governs both modes — value equality cannot
/// distinguish inherited from explicit. `None` = no separate thinking ceiling.
pub(crate) fn thinking_output_cap(
    output_override: bool,
    row: Option<&LlmModelEntry>,
) -> Option<u32> {
    if output_override {
        return None;
    }
    row?.thinking.and_then(|t| t.max_output_tokens)
}

/// Record a content block the Chat wire envelope cannot represent as an
/// `OptionAdjustment` + `tracing::warn!` — a drop must never be silent
/// (polaris/observability: 错误不得静默). Follows the `content_block`
/// adjustment convention of `AnthropicProfile::encode_multimodal_block`.
fn record_dropped_block(
    adjustments: &mut Vec<OptionAdjustment>,
    role: &'static str,
    kind: &'static str,
) {
    tracing::warn!(
        role,
        block_kind = kind,
        "chat request build: dropping content block the Chat wire envelope cannot represent"
    );
    adjustments.push(OptionAdjustment {
        option: "content_block".into(),
        requested: json!(kind),
        applied: json!(null),
        reason: "chat_unsupported_content_block".into(),
    });
}

/// Encode an `Image` block as the canonical Chat `image_url` content part:
/// `Url` passes through, `Base64` becomes a `data:` URL, `detail` is forwarded.
/// Returns `None` for media-source kinds added to the protocol later; the caller
/// records the drop.
fn encode_image_url_part(source: &MediaSource, detail: Option<&str>) -> Option<Value> {
    let url = match source {
        MediaSource::Url { url } => url.clone(),
        MediaSource::Base64 { media_type, data } => format!("data:{media_type};base64,{data}"),
        _ => return None,
    };
    let mut image_url = json!({ "url": url });
    if let Some(d) = detail {
        image_url["detail"] = json!(d);
    }
    Some(json!({"type": "image_url", "image_url": image_url}))
}

/// The shared Chat adapter. Constructed by each provider's `build_chat_adapter`
/// with a fully resolved endpoint/headers and the provider's profile.
pub struct ChatAdapter {
    target: crate::routing::Target,
    model: String,
    max_tokens: Option<u32>,
    direct: bool,
    facts: crate::ChatModelFacts,
    /// Whether the deployment explicitly set `max_output_tokens` before the
    /// catalog merge; an explicit override governs both thinking modes.
    output_override: bool,
    entry: &'static ProviderEntry,
    catalog: Option<&'static LlmModelEntry>,
    profile: &'static dyn ProviderProfile,
}

impl std::fmt::Debug for ChatAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatAdapter")
            .field("provider", &self.entry.name)
            .field("model", &self.model)
            .field("max_tokens", &self.max_tokens)
            .finish()
    }
}

fn encode_tools(body: &mut Value, tools: &[ToolDef]) {
    if !tools.is_empty() {
        body["tools"] = Value::Array(
            tools
                .iter()
                .map(|tool| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.input_schema
                        }
                    })
                })
                .collect(),
        );
    }
}

impl ChatAdapter {
    /// Build the Chat adapter for `resolved` provider/model. `api_url` is the
    /// already-resolved complete endpoint (the caller applies the provider's
    /// base-URL + path rules); `extra_headers` are resolved from the entry.
    #[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (workspace convention)
    pub fn build(
        config: &ProviderConfig,
        resolved: &ResolvedModel<'_>,
        api_key: String,
        api_url: String,
    ) -> Result<Box<dyn ModelAdapter>, ProtocolError> {
        let mut headers = resolve_headers(resolved.provider);
        headers.push(("authorization", format!("Bearer {api_key}")));
        let target = crate::routing::Target::shared(api_url.clone(), headers);
        Ok(Box::new(Self::configured(
            config, resolved, target, &api_url,
        )?))
    }

    #[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context
    pub(crate) fn configured(
        config: &ProviderConfig,
        resolved: &ResolvedModel<'_>,
        target: crate::routing::Target,
        api_url: &str,
    ) -> Result<Self, ProtocolError> {
        let profile = resolved
            .provider
            .profile_for(Protocol::Chat)
            .unwrap_or(&CANONICAL_CHAT);
        let (direct, catalog) = crate::catalog::deployment_model(
            &config.provider,
            resolved.protocol,
            api_url,
            resolved.model,
        );
        // Capture explicit-override provenance before the catalog merge fills
        // `max_output_tokens`; post-merge value equality cannot recover it.
        let output_override = resolved.facts.max_output_tokens.is_some();
        let facts = resolved.facts.with_catalog(catalog);
        // Construction validates against the absolute ceiling across thinking
        // modes; each request re-validates against its effective mode's cap.
        let ceiling = facts
            .max_output_tokens
            .max(thinking_output_cap(output_override, catalog));
        check_output_limit(config.max_tokens, ceiling).map_err(ProtocolError::from)?;
        Ok(ChatAdapter {
            target,
            model: resolved.model.to_string(),
            max_tokens: config.max_tokens,
            direct,
            facts,
            output_override,
            entry: resolved.provider,
            catalog,
            profile,
        })
    }

    pub(crate) fn routed(
        cx: &ResolvedModel<'_>,
        target: crate::routing::Target,
        replay: Option<&'static str>,
    ) -> Self {
        let profile = routed::profile(cx.direct, replay);
        Self {
            target,
            model: cx.model.into(),
            max_tokens: None,
            direct: cx.direct,
            // Routed facts are never catalog-merged, so `Some` is explicit.
            output_override: cx.facts.max_output_tokens.is_some(),
            facts: cx.facts.clone(),
            entry: cx.provider,
            catalog: cx.catalog,
            profile,
        }
    }
    fn cx(&self) -> ResolvedModel<'_> {
        ResolvedModel {
            provider: self.entry,
            protocol: Protocol::Chat,
            model: &self.model,
            catalog: self.catalog,
            direct: self.direct,
            facts: &self.facts,
        }
    }

    /// Build a Chat adapter for `provider`/`model` with an explicit endpoint, for
    /// the per-provider request/response assertion suites.
    #[cfg(test)]
    pub(crate) fn for_test(provider: &str, model: &str, api_url: &str, max_tokens: u32) -> Self {
        Self::for_test_with_facts(
            provider,
            model,
            api_url,
            max_tokens,
            crate::ChatModelFacts::default(),
        )
    }

    /// [`for_test`](Self::for_test) with explicit deployment facts, so override
    /// provenance (including values equal to the catalog default) is testable.
    #[cfg(test)]
    pub(crate) fn for_test_with_facts(
        provider: &str,
        model: &str,
        api_url: &str,
        max_tokens: u32,
        facts: crate::ChatModelFacts,
    ) -> Self {
        let entry = crate::protocol::provider_entry(provider).expect("provider entry");
        let profile = entry.profile_for(Protocol::Chat).unwrap_or(&CANONICAL_CHAT);
        let catalog = crate::catalog::find_model(model);
        let output_override = facts.max_output_tokens.is_some();
        ChatAdapter {
            target: crate::routing::Target::shared(api_url.into(), {
                let mut h = resolve_headers(entry);
                h.push(("authorization", "Bearer test-key".into()));
                h
            }),
            model: model.to_string(),
            max_tokens: Some(max_tokens),
            direct: true,
            facts: facts.with_catalog(catalog),
            output_override,
            entry,
            catalog,
            profile,
        }
    }

    /// Build the request body from **effective** options (post-preflight). The
    /// message envelope is canonical; the profile injects reasoning replay and
    /// lowers the remaining options (reasoning dialect / sampling / cache).
    #[allow(clippy::result_large_err)] // justified: ModelError carries diagnostic context (workspace convention)
    fn build_request_body(
        &self,
        effective_options: &RequestOptions,
        messages: &[Message],
        tools: &[ToolDef],
    ) -> Result<(Value, Vec<OptionAdjustment>), ModelError> {
        let cx = self.cx();
        self.profile
            .validate_functions(&cx, effective_options.thinking, !tools.is_empty())?;
        let mut api_messages: Vec<Value> = Vec::new();
        let mut adjustments = Vec::new();

        for message in messages {
            let effective_role = downgrade_minimax_role(message.role, &mut adjustments);
            match effective_role {
                CompatibleRole::System => {
                    // The Chat system envelope is a plain string — every
                    // non-Text block is dropped, visibly.
                    let mut text_parts = Vec::new();
                    for block in &message.content {
                        match block {
                            ContentBlock::Text(t) => text_parts.push(t.clone()),
                            other => record_dropped_block(
                                &mut adjustments,
                                "system",
                                content_block_kind(other),
                            ),
                        }
                    }
                    api_messages.push(json!({"role": "system", "content": text_parts.join("\n")}));
                }
                CompatibleRole::User => {
                    let images_supported = matches!(
                        self.profile.chat_image_input(&cx),
                        ImageInputSupport::Supported
                    );
                    let mut text_parts = Vec::new();
                    // Ordered text/image content parts, used only when at
                    // least one media part was encoded; otherwise `content` stays
                    // the joined string (byte-for-byte the text-only shape).
                    let mut parts: Vec<Value> = Vec::new();
                    let mut image_parts = 0usize;
                    let mut tool_results = Vec::new();
                    for block in &message.content {
                        match block {
                            ContentBlock::Text(t) => {
                                text_parts.push(t.clone());
                                parts.push(json!({"type": "text", "text": t}));
                            }
                            ContentBlock::ToolResult {
                                tool_use_id,
                                content,
                            } => tool_results.push((tool_use_id.clone(), content.clone())),
                            ContentBlock::Audio {
                                source: MediaSource::Base64 { media_type, data },
                            } if self.profile.chat_input_audio() => {
                                let format = match media_type.as_str() {
                                    "audio/wav" | "audio/x-wav" => "wav",
                                    "audio/mpeg" | "audio/mp3" => "mp3",
                                    _ => {
                                        return Err(ModelError::internal(
                                            "Unsupported Chat input audio format",
                                            "invalid_content",
                                        ))
                                    }
                                };
                                parts.push(json!({"type":"input_audio","input_audio":{"data":data,"format":format}}));
                            }
                            ContentBlock::Image { source, detail } if images_supported => {
                                match encode_image_url_part(source, detail.as_deref()) {
                                    Some(part) => {
                                        parts.push(part);
                                        image_parts += 1;
                                    }
                                    None => record_dropped_block(&mut adjustments, "user", "image"),
                                }
                            }
                            other => record_dropped_block(
                                &mut adjustments,
                                "user",
                                content_block_kind(other),
                            ),
                        }
                    }
                    // Emit tool results first, then preserve any following user input.
                    let has_results = !tool_results.is_empty();
                    for (tool_call_id, content) in tool_results {
                        let content_str = match &content {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        };
                        api_messages.push(json!({
                            "role": "tool",
                            "tool_call_id": tool_call_id,
                            "content": content_str
                        }));
                    }
                    if has_results && !self.profile.chat_content_after_results() {
                        if !text_parts.is_empty() {
                            record_dropped_block(&mut adjustments, "user", "text");
                        }
                        for _ in 0..image_parts {
                            record_dropped_block(&mut adjustments, "user", "image");
                        }
                    } else if parts.len() > text_parts.len() {
                        api_messages.push(json!({"role": "user", "content": parts}));
                    } else if !has_results || !text_parts.is_empty() {
                        api_messages
                            .push(json!({"role": "user", "content": text_parts.join("\n")}));
                    }
                }
                CompatibleRole::Assistant => {
                    let mut text_parts = Vec::new();
                    let mut tool_calls_arr = Vec::new();
                    for block in &message.content {
                        match block {
                            ContentBlock::Text(t) => text_parts.push(t.clone()),
                            ContentBlock::ToolUse { id, name, input } => {
                                tool_calls_arr.push(json!({
                                    "id": id,
                                    "type": "function",
                                    "function": {"name": name, "arguments": input.to_string()}
                                }));
                            }
                            // Thinking replay is the profile's job
                            // (`replay_reasoning` below) — not a drop.
                            ContentBlock::Thinking { .. } => {}
                            other => record_dropped_block(
                                &mut adjustments,
                                "assistant",
                                content_block_kind(other),
                            ),
                        }
                    }
                    let mut msg = json!({"role": "assistant"});
                    if !text_parts.is_empty() {
                        msg["content"] = json!(text_parts.join("\n"));
                    } else if tool_calls_arr.is_empty() {
                        msg["content"] = json!("");
                    }
                    if !tool_calls_arr.is_empty() {
                        msg["tool_calls"] = Value::Array(tool_calls_arr);
                    }
                    // Reasoning replay is the profile's job (canonical drops it).
                    self.profile
                        .replay_reasoning(&cx, &mut msg, &message.content)?;
                    api_messages.push(msg);
                }
                CompatibleRole::Tool => {
                    // Legacy role: only reachable from pre-C7 snapshots — new
                    // runs push tool results as `Role::User` (actor.rs).
                    for block in &message.content {
                        match block {
                            ContentBlock::ToolResult {
                                tool_use_id,
                                content,
                            } => {
                                let content_str = match content {
                                    Value::String(s) => s.clone(),
                                    other => other.to_string(),
                                };
                                api_messages.push(json!({
                                    "role": "tool",
                                    "tool_call_id": tool_use_id,
                                    "content": content_str
                                }));
                            }
                            other => record_dropped_block(
                                &mut adjustments,
                                "tool",
                                content_block_kind(other),
                            ),
                        }
                    }
                }
            }
        }

        let requested = effective_options.max_tokens.or(self.max_tokens);
        let ceiling = if effective_options.thinking != ThinkingLevel::Off {
            thinking_output_cap(self.output_override, self.catalog).or(self.facts.max_output_tokens)
        } else {
            self.facts.max_output_tokens
        };
        check_output_limit(requested, ceiling)?;
        let mut body = json!({
            "model": self.model,
            "messages": api_messages,
            "stream": true,
            "stream_options": {"include_usage": true}
        });

        if let Some(n) = requested.or_else(|| {
            self.facts
                .max_output_tokens
                .map(|n| n.min(crate::defaults::MAX_TOKENS))
        }) {
            body[self.profile.chat_token_limit_field()] = json!(n);
        }

        if let Some(tier) = &effective_options.service_tier {
            body["service_tier"] = json!(tier);
        }
        if effective_options.response_format == ResponseFormat::JsonObject {
            body["response_format"] = json!({"type": "json_object"});
        }

        encode_tools(&mut body, tools);

        adjustments.extend(
            self.profile
                .lower_options(&cx, effective_options, &mut body),
        );
        crate::generation::apply(
            crate::routing::Api::Chat,
            effective_options,
            tools,
            &mut body,
        )?;
        Ok((body, adjustments))
    }

    /// Pre-flight + build, combined — the request body plus every request-side
    /// adjustment. Used by the per-provider request assertion suites.
    #[cfg(test)]
    #[allow(clippy::result_large_err)] // justified: ModelError carries diagnostic context (workspace convention)
    pub(crate) fn request_body_for_test(
        &self,
        messages: &[Message],
        tools: &[ToolDef],
        options: &RequestOptions,
    ) -> Result<(Value, Vec<OptionAdjustment>), ModelError> {
        let cx = self.cx();
        let (effective, mut adjustments) = resolve_chat_preflight(self.profile, &cx, options)?;
        resolve_chat_content_preflight(self.profile, &cx, messages, options.compatibility_policy)?;
        let (body, body_adj) = self.build_request_body(&effective, messages, tools)?;
        adjustments.extend(body_adj);
        Ok((body, adjustments))
    }
}

#[async_trait]
impl ModelAdapter for ChatAdapter {
    fn provider_name(&self) -> &str {
        self.entry.name
    }

    fn model_name(&self) -> &str {
        &self.model
    }

    fn capabilities(&self) -> ModelCapabilities {
        let mut caps = self.profile.capabilities(&self.cx());
        // Absolute ceiling across thinking modes: the catalog thinking cap when
        // declared and not explicitly overridden. Data-driven — rows without a
        // thinking cap (every non-Qwen4 model today) leave the report unchanged.
        caps.max_output_tokens = caps
            .max_output_tokens
            .max(thinking_output_cap(self.output_override, self.catalog));
        caps
    }

    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDef],
        options: &RequestOptions,
        tx: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let provider = self.entry.name;
        let _span = telemetry::model_complete_span(provider, &self.model, tx.is_some());
        let cx = self.cx();

        // Uniform CompatibilityPolicy handling (Strict errors / degrades).
        let (effective_options, mut option_adjustments) =
            resolve_chat_preflight(self.profile, &cx, options)?;
        resolve_chat_content_preflight(self.profile, &cx, messages, options.compatibility_policy)?;

        let (body, body_adjustments) =
            self.build_request_body(&effective_options, messages, tools)?;
        option_adjustments.extend(body_adjustments);

        let request = self.target.post().json(&body);
        let start = Instant::now();
        let response = request.send().await.map_err(|e| {
            telemetry::record_model_error(provider, &self.model, start.elapsed());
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
            let body_text = if self.target.isolated() {
                String::new()
            } else {
                response.text().await.unwrap_or_default()
            };
            let upstream_body: Option<Value> = serde_json::from_str(&body_text).ok();
            let (upstream_code, upstream_msg) = upstream_body
                .as_ref()
                .and_then(|b| b.get("error"))
                .map(|err| {
                    (
                        err.get("type")
                            .or_else(|| err.get("code"))
                            .and_then(|v| v.as_str())
                            .map(String::from),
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

        let stream = response.bytes_stream();
        let tx_ref = tx.as_ref();
        let (reasoning_field, reasoning_details_field) = self.profile.chat_sse_reasoning(&cx);
        let sse = crate::sse::parse_openai_sse_stream(
            stream,
            tx_ref,
            reasoning_field,
            reasoning_details_field,
            start,
        )
        .await
        .map_err(|mut e| {
            telemetry::record_model_error(provider, &self.model, start.elapsed());
            e.provider = Some(provider.into());
            e
        })?;

        let content = sse.content;
        let mut usage = sse.usage;
        let stop_reason = normalize_chat_stop_reason(sse.stop_reason);
        let first_token_latency = sse.first_token_latency;

        option_adjustments.extend(self.profile.interpret_usage(&cx, &Value::Null, &mut usage));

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
            first_token_latency,
            Some(duration),
        );

        Ok(ModelResponse {
            content,
            usage,
            stop_reason,
            option_adjustments,
        })
    }
}
