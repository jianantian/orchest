//! Bind one protocol, target and immutable capability snapshot for a run.
use super::{Api, Plan, Protocol};
use crate::{
    protocol::ResolvedModel, ChatModelFacts, ContentBlock, Message, ModelAdapter,
    ModelCapabilities, ModelError, ModelResponse, RequestOptions, StreamEvent, ThinkingLevel,
    ToolDef,
};
use async_trait::async_trait;
use orchest_protocol::{CapabilitySource, Modality};

use tokio::sync::mpsc;

impl Plan<'_> {
    /// Pass Some((user_agent, session_id)) for Go, None for direct providers.
    /// Pass the adapter to AgentRun::start and use plan.options() in AgentConfig.
    pub fn bind(&self, session: Option<(&str, &str)>) -> Result<Box<dyn ModelAdapter>, ModelError> {
        let api = self.route.api;
        let entry = self.deployment.entry;
        let target = self.deployment.target(api, session)?;
        let catalog = if self.direct {
            crate::catalog::deployment_model(
                entry.name,
                Protocol::Chat,
                crate::defaults::openai::API_URL,
                &self.model,
            )
            .1
        } else {
            None
        };
        let facts = ChatModelFacts {
            context_window_size: self.route.context_window,
            max_output_tokens: self.route.max_output_tokens,
            pricing: catalog.and_then(|c| c.pricing.clone()),
        };
        facts.validate()?;
        let cx = ResolvedModel {
            provider: entry,
            protocol: api.protocol(),
            model: &self.model,
            direct: self.direct,
            catalog,
            facts: &facts,
        };
        let mut caps = crate::protocol::canonical_chat_capabilities(&cx);
        caps.streaming = self.route.streaming;
        caps.tool_use = self.route.tools;
        caps.parallel_tool_use = false;
        caps.reasoning.efforts = self.route.efforts.clone();
        caps.reasoning.supported = caps
            .reasoning
            .efforts
            .iter()
            .any(|l| *l != ThinkingLevel::Disabled);
        caps.reasoning.replay_metadata_required = api != Api::Chat || self.route.replay.is_some();
        if !self.direct {
            caps.source = CapabilitySource::ProviderMetadata;
        }
        bind(
            &cx,
            target,
            caps,
            self.request.clone(),
            Binding::Planned(self.route.replay),
        )
    }
}

#[derive(Clone, Copy)]
pub(super) enum Binding {
    Planned(Option<&'static str>),
    Conservative,
    Declared,
}

pub(super) fn bind(
    cx: &ResolvedModel<'_>,
    target: super::Target,
    caps: ModelCapabilities,
    request: super::Requirements,
    binding: Binding,
) -> Result<Box<dyn ModelAdapter>, ModelError> {
    let inner: Box<dyn ModelAdapter> = match cx.protocol {
        Protocol::Chat => {
            let Binding::Planned(replay) = binding else {
                return Err(ModelError::internal(
                    "Chat requires discovery",
                    "unsupported_api",
                ));
            };
            Box::new(crate::chat::ChatAdapter::routed(cx, target, replay))
        }
        Protocol::Messages => Box::new(crate::messages::MessagesAdapter::routed(
            cx,
            target,
            matches!(binding, Binding::Declared),
        )),
        Protocol::Responses => {
            crate::responses::build(cx, None, target, cx.facts.clone(), caps.clone())?
        }
    };
    Ok(Box::new(Bound {
        inner,
        caps,
        request,
        protocol: cx.protocol,
        binding,
    }))
}

struct Bound {
    inner: Box<dyn ModelAdapter>,
    caps: ModelCapabilities,
    request: super::Requirements,
    protocol: Protocol,
    binding: Binding,
}

#[async_trait]
impl ModelAdapter for Bound {
    fn model_name(&self) -> &str {
        self.inner.model_name()
    }
    fn provider_name(&self) -> &str {
        self.inner.provider_name()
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
        let invalid =
            || ModelError::internal("Request differs from the admitted route", "route_mismatch");
        let mut effective = opts.clone();
        if !matches!(self.binding, Binding::Planned(_)) {
            if opts.cache_policy == crate::CachePolicy::Long {
                return Err(invalid());
            }
            effective.cache_policy = crate::CachePolicy::None;
            if matches!(self.binding, Binding::Declared) {
                if opts.thinking != ThinkingLevel::Off
                    && !self.caps.reasoning.efforts.contains(&opts.thinking)
                {
                    if opts.compatibility_policy == crate::CompatibilityPolicy::Strict {
                        return Err(invalid());
                    }
                    effective.thinking = ThinkingLevel::Off;
                }
            } else if opts.compatibility_policy == crate::CompatibilityPolicy::Coerce
                && opts.thinking == ThinkingLevel::default()
            {
                effective.thinking = ThinkingLevel::Off;
            }
        }
        if self
            .request
            .max_tokens
            .is_some_and(|n| opts.max_tokens.is_some_and(|m| m > n))
            || opts.max_tokens == Some(0)
            || (!matches!(self.binding, Binding::Declared)
                && effective.thinking != self.request.effort.unwrap_or_default())
            || opts.thinking_budget_tokens.is_some()
            || (!tools.is_empty() && !self.request.tools)
            || (self.protocol == Protocol::Messages
                && opts.response_format == crate::ResponseFormat::JsonObject)
        {
            return Err(invalid());
        }
        let mut pending = std::collections::HashSet::new();
        for msg in messages {
            for block in &msg.content {
                match block {
                    ContentBlock::Text(_) if self.request.inputs.contains(&Modality::Text) => {}
                    ContentBlock::AssistantPhase(_)
                        if self.protocol == Protocol::Responses
                            && msg.role == crate::Role::Assistant => {}
                    ContentBlock::Thinking { .. } => {}
                    ContentBlock::Audio {
                        source: crate::MediaSource::Base64 { .. },
                    } if self.protocol == Protocol::Chat
                        && msg.role == crate::Role::User
                        && self.request.inputs.contains(&Modality::Audio) => {}
                    ContentBlock::Image { .. }
                        if msg.role == crate::Role::User
                            && self.request.inputs.contains(&Modality::Image) => {}
                    ContentBlock::ToolUse { id, .. }
                        if self.request.tools
                            && msg.role == crate::Role::Assistant
                            && pending.insert(id) => {}
                    ContentBlock::ToolResult { tool_use_id, .. }
                        if matches!(msg.role, crate::Role::Tool | crate::Role::User)
                            && pending.remove(tool_use_id) => {}
                    _ => return Err(invalid()),
                }
            }
        }
        if !pending.is_empty() {
            return Err(invalid());
        }
        effective.max_tokens = opts.max_tokens.or(self.request.max_tokens);
        let mut response = self
            .inner
            .complete(messages, tools, &effective, tx)
            .await
            .map_err(|e| {
                // Preserve actionable local classifications without forwarding upstream text.
                let code = e
                    .code
                    .as_deref()
                    .filter(|code| {
                        matches!(
                            *code,
                            "http_rejection"
                                | "request_failed"
                                | "timeout"
                                | "response_failed"
                                | "response_incomplete"
                                | "max_output_tokens"
                                | "content_filter"
                                | "upstream_stream_error"
                                | "stream_interrupted"
                                | "invalid_utf8"
                                | "invalid_json"
                                | "invalid_tool_arguments"
                                | "stream_error"
                                | "unsupported_option"
                                | "invalid_request"
                                | "invalid_stream_content"
                                | "invalid_content"
                        )
                    })
                    .unwrap_or("inference_failed");
                let mut err = ModelError::internal("Routed inference request failed", code);
                err.provider = Some(self.provider_name().into());
                err.status = e.status;
                err.retry_after_secs = e.retry_after_secs;
                // Never forward an inner diagnostic body, even for malformed SSE.
                if let Some(detail) = e.diagnostic() {
                    err.upstream = detail.sanitized_upstream().map(Into::into);
                }
                err
            })?;
        if matches!(self.binding, Binding::Declared) {
            let mut fields = serde_json::json!({});
            crate::reasoning::apply_effort(&mut fields, self.protocol, effective.thinking);
            response.option_adjustments.push(crate::OptionAdjustment {
                option: "reasoning_wire".into(),
                requested: serde_json::json!(opts.thinking),
                applied: fields,
                reason: if effective.thinking != opts.thinking {
                    "undeclared_effort_omitted"
                } else if opts.thinking == ThinkingLevel::Off {
                    "provider_default"
                } else {
                    "deployment_declared"
                }
                .into(),
            });
        } else if effective.thinking != opts.thinking {
            response.option_adjustments.push(crate::OptionAdjustment {
                option: "thinking".into(),
                requested: serde_json::json!(opts.thinking),
                applied: serde_json::json!(effective.thinking),
                reason: "unverified_reasoning_effort".into(),
            });
        }
        Ok(response)
    }
}
