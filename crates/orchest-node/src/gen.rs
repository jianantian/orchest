use napi::{Env, JsObject};
use napi_derive::napi;
use orchest_protocol::{ErrorCode, ProtocolError};
use std::sync::Arc;
use tokio::sync::Notify;

#[napi]
pub struct NativeGeneration {
    stopped: Arc<Notify>,
}

#[napi]
impl NativeGeneration {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            stopped: Arc::default(),
        }
    }

    #[napi]
    pub fn stop_waiting(&self) {
        self.stopped.notify_one();
    }

    #[napi]
    pub fn generate(&self, env: Env, input: String) -> napi::Result<JsObject> {
        let stopped = self.stopped.clone();
        env.execute_tokio_future(async move {
            let input = serde_json::from_str(&input).map_err(|_| super::error::protocol_error(
                ProtocolError::new(ErrorCode::InvalidRequest, "invalid generation JSON")
            ))?;
            let result = tokio::select! {
                biased;
                _ = stopped.notified() => Err(ProtocolError::new(
                    ErrorCode::Cancelled, "generation wait cancelled; upstream task may still be running",
                )),
                result = orchest_provider::gen::generate(input) => result,
            }.map_err(super::error::protocol_error)?;
            serde_json::to_value(result).map_err(|error| napi::Error::from_reason(error.to_string()))
        }, |_, value| Ok(value))
    }
}
