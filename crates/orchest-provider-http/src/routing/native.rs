//! Explicit HTTP generation calls for fields outside ChatModel's common contract.
//! No model selection, AgentRun, tool execution or automatic host selection.
use super::{Api, Deployment, Target};
use crate::{wire, ModelError};
use serde_json::{json, Value};
use tokio::sync::mpsc;

/// An authenticated, fixed-endpoint client for one generation API.
/// Treat requests and responses as sensitive. Only send trusted request bodies:
/// provider-hosted tools, storage and approvals are controlled by the caller.
pub struct NativeClient {
    target: Target,
    api: Api,
    anthropic_beta: Option<reqwest::header::HeaderValue>,
}

/// One JSON SSE frame. Chat's non-JSON `[DONE]` is consumed by the transport.
/// Terminal JSON frames are delivered before the stream future resolves.
pub struct NativeEvent {
    pub event: Option<String>,
    pub data: Value,
}

impl Deployment {
    /// Explicit wire-level access. This does not consult model discovery or
    /// perform the preflight checks of ModelRoutes. Use bind for AgentRun.
    pub fn native(
        &self,
        api: Api,
        session: Option<(&str, &str)>,
    ) -> Result<NativeClient, ModelError> {
        if !self.entry.protocols.contains(&api.protocol()) {
            return Err(ModelError::internal(
                "API unavailable on deployment",
                "unsupported_protocol",
            ));
        }
        Ok(NativeClient {
            target: self.target(api, session)?,
            api,
            anthropic_beta: None,
        })
    }
}

fn invalid() -> ModelError {
    ModelError::internal("Invalid native API payload", "invalid_json")
}

impl NativeClient {
    /// Enable explicitly selected Messages beta features. No arbitrary headers.
    pub fn with_anthropic_beta(mut self, features: &str) -> Result<Self, ModelError> {
        if self.api != Api::Messages || features.trim().is_empty() {
            return Err(ModelError::internal(
                "Expected Messages beta features",
                "invalid_request",
            ));
        }
        self.anthropic_beta = Some(reqwest::header::HeaderValue::from_str(features).map_err(
            |_| ModelError::internal("Invalid Messages beta features", "invalid_header"),
        )?);
        Ok(self)
    }

    async fn post(&self, mut body: Value, stream: bool) -> Result<reqwest::Response, ModelError> {
        if !body.is_object() || body.get("stream").is_some_and(|s| s != stream) {
            return Err(ModelError::internal(
                "Expected an object with matching stream mode",
                "invalid_request",
            ));
        }
        body["stream"] = json!(stream);
        let mut request = self.target.post();
        if let Some(value) = &self.anthropic_beta {
            request = request.header("anthropic-beta", value);
        }
        let response = request
            .json(&body)
            .send()
            .await
            .map_err(|_| ModelError::internal("Native API request failed", "request_failed"))?;
        if !response.status().is_success() {
            let mut error = ModelError::internal("Native API HTTP error", "http_error");
            error.status = Some(response.status().as_u16());
            error.retry_after_secs = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok()?.parse().ok());
            return Err(error);
        }
        Ok(response)
    }

    /// Send vendor JSON and retain all response fields, including provider
    /// termination details and usage. The provider validates model-specific fields.
    pub async fn complete(&self, body: Value) -> Result<Value, ModelError> {
        let result: Value = self
            .post(body, false)
            .await?
            .json()
            .await
            .map_err(|_| invalid())?;
        if !result.is_object() {
            return Err(invalid());
        }
        Ok(result)
    }

    /// Stream vendor events, including unknown event types, with backpressure.
    /// Read the channel concurrently. Dropping the receiver cancels the request.
    pub async fn stream(
        &self,
        body: Value,
        tx: mpsc::Sender<NativeEvent>,
    ) -> Result<(), ModelError> {
        let mut response = tokio::select! {
            _=tx.closed()=>return Err(cancelled()),
            response=self.post(body,true)=>response?,
        };
        let mut frames = wire::Frames::default();
        loop {
            let chunk = tokio::select! {
                _=tx.closed()=>return Err(cancelled()),
                part=response.chunk()=>part.map_err(|_|interrupted())?.ok_or_else(interrupted)?,
            };
            for frame in frames.push(&chunk)? {
                if self.api == Api::Chat
                    && frame.data == "[DONE]"
                    && frame.event.as_deref() != Some("error")
                {
                    return Ok(());
                }
                let data: Value = wire::parse_json(&frame.data)?;
                if !data.is_object() {
                    return Err(invalid());
                }
                let event = if self.api == Api::Chat
                    || (frame.event.is_none() && data.get("type").is_none())
                {
                    frame
                        .event
                        .or_else(|| data["type"].as_str().map(str::to_owned))
                } else {
                    Some(wire::event_type(frame.event.as_deref(), &data)?.to_owned())
                };
                let end = match (self.api, event.as_deref()) {
                    (_, Some("error")) => Some(Err(wire::stream_error(&data))),
                    (_, _) if !data["error"].is_null() => Some(Err(wire::stream_error(&data))),
                    (Api::Responses, Some("response.completed"))
                        if data["response"]
                            .get("status")
                            .is_some_and(|s| s != "completed")
                            || !data["response"]["error"].is_null() =>
                    {
                        Some(Err(wire::response_error(&data)))
                    }
                    (Api::Messages, Some("message_stop"))
                    | (Api::Responses, Some("response.completed")) => Some(Ok(())),
                    (Api::Responses, Some("response.failed" | "response.incomplete")) => {
                        Some(Err(wire::response_error(&data)))
                    }
                    _ => None,
                };
                tx.send(NativeEvent { event, data })
                    .await
                    .map_err(|_| cancelled())?;
                if let Some(result) = end {
                    return result;
                }
            }
        }
    }
}

fn interrupted() -> ModelError {
    ModelError::internal("Missing terminal SSE event", "stream_interrupted")
}
fn cancelled() -> ModelError {
    ModelError::internal("Native event receiver closed", "cancelled")
}
