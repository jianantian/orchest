use napi_derive::napi;
use orchest_protocol::{ErrorCode, ProtocolError};
use serde_json::Value;
use tokio::sync::Notify;

#[napi]
pub struct NativeGeneration {
    stopped: Notify,
}

#[napi]
impl NativeGeneration {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            stopped: Notify::new(),
        }
    }

    #[napi]
    pub fn stop_waiting(&self) {
        self.stopped.notify_one();
    }

    #[napi]
    pub async fn generate(&self, input: Value) -> napi::Result<Value> {
        let result = tokio::select! {
            biased;
            _ = self.stopped.notified() => Err(ProtocolError::new(
                ErrorCode::Cancelled, "generation wait cancelled; upstream task may still be running",
            )),
            result = orchest_provider::gen::generate(input) => result,
        }.map_err(super::error::protocol_error)?;
        serde_json::to_value(result).map_err(|error| napi::Error::from_reason(error.to_string()))
    }
}
