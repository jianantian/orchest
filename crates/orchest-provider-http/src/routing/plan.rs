use super::{Api, Deployment};
use crate::{reasoning::Wire, ModelError, RequestOptions, ThinkingLevel};
use orchest_protocol::Modality;
/// Omit the protocol for automatic selection. None effort requests the SDK
/// default (Medium). Off omits the wire option. Disabled sends explicit none.
#[derive(Clone, Debug)]
pub struct Requirements {
    pub api: Option<Api>,
    pub streaming: bool,
    pub tools: bool,
    pub inputs: Vec<Modality>,
    pub effort: Option<ThinkingLevel>,
    pub max_tokens: Option<u32>,
}
impl Default for Requirements {
    fn default() -> Self {
        Self {
            api: None,
            streaming: true,
            tools: false,
            inputs: vec![Modality::Text],
            effort: None,
            max_tokens: None,
        }
    }
}

#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Route {
    pub api: Api,
    pub streaming: bool,
    pub tools: bool,
    pub inputs: Vec<Modality>,
    pub efforts: Vec<ThinkingLevel>,
    pub context_window: Option<u64>,
    pub max_input_tokens: Option<u64>,
    pub max_output_tokens: Option<u32>,
    pub(super) replay: Option<&'static str>,
}

pub struct ModelRoutes<'a> {
    pub(super) deployment: &'a Deployment,
    pub(super) model: String,
    pub(super) routes: Vec<Route>,
    pub(super) recommended: Option<Api>,
    pub(super) direct: bool,
}

impl<'a> ModelRoutes<'a> {
    pub fn available(&self) -> &[Route] {
        &self.routes
    }
    pub fn recommended(&self) -> Option<Api> {
        self.recommended
    }

    /// No I/O. Explicit selection has no fallback. Otherwise the upstream
    /// recommendation wins, followed by Responses, Messages and Chat.
    pub fn preflight(&self, req: &Requirements) -> Result<Plan<'a>, ModelError> {
        let mut reasons = Vec::new();
        let mut candidates: Vec<_> = self
            .routes
            .iter()
            .filter(|r| req.api.is_none_or(|api| api == r.api))
            .collect();
        candidates.sort_by_key(|r| self.recommended != Some(r.api));
        for route in candidates {
            match route.check(req, self.direct, &self.model) {
                Err(reason) => reasons.push(format!("{:?}: {reason}", route.api)),
                Ok(wire) => {
                    return Ok(Plan {
                        deployment: self.deployment,
                        model: self.model.clone(),
                        route: route.clone(),
                        request: req.clone(),
                        wire,
                        direct: self.direct,
                    })
                }
            }
        }
        if reasons.is_empty() {
            reasons.push("Requested API unavailable for this model".into());
        }
        Err(ModelError::internal(
            reasons.join(", "),
            "no_compatible_route",
        ))
    }
}

impl Route {
    fn check(&self, req: &Requirements, direct: bool, model: &str) -> Result<Wire, &'static str> {
        if !self.streaming {
            return Err(if req.streaming {
                "streaming unavailable"
            } else {
                "SDK requires a streaming transport"
            });
        }
        if req.tools && !self.tools {
            return Err("function tools unavailable");
        }
        if !req.inputs.iter().all(|m| self.inputs.contains(m)) {
            return Err("input modality unavailable");
        }
        if req
            .max_tokens
            .is_some_and(|n| n == 0 || self.max_output_tokens.is_some_and(|limit| n > limit))
        {
            return Err("output limit exceeded");
        }
        let level = req.effort.unwrap_or_default();
        if level != ThinkingLevel::Off && !self.efforts.contains(&level) {
            return Err("exact reasoning effort unavailable");
        }
        if direct {
            return crate::reasoning::streaming_plan(
                model,
                self.api == Api::Responses,
                req.tools,
                req.effort,
            )
            .map(|p| p.wire)
            .map_err(|_| "unsupported tools and effort combination");
        }
        Ok(match level {
            ThinkingLevel::Off => Wire::Omitted,
            ThinkingLevel::Disabled => Wire::Disabled,
            level => Wire::Effort(crate::reasoning::name(level).into()),
        })
    }
}

/// A frozen route with the original request, effective options and wire effort.
/// Binding copies the facts into a standalone ChatModel.
pub struct Plan<'a> {
    pub(super) deployment: &'a Deployment,
    pub(super) model: String,
    pub(super) route: Route,
    pub(super) request: Requirements,
    wire: Wire,
    pub(super) direct: bool,
}
impl Plan<'_> {
    pub fn route(&self) -> &Route {
        &self.route
    }
    pub fn requested(&self) -> &Requirements {
        &self.request
    }
    pub fn wire(&self) -> &Wire {
        &self.wire
    }
    pub fn options(&self) -> RequestOptions {
        RequestOptions {
            thinking: self.request.effort.unwrap_or_default(),
            max_tokens: self.request.max_tokens,
            ..Default::default()
        }
    }
}
