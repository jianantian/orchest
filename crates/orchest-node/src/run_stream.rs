use std::sync::Arc;

use napi_derive::napi;
use orchest::bindings::run::{BindingRunError, BindingRunStream};
use orchest::bindings::run_event_to_wire_value;
use orchest::bindings::session::BindingSessionOptions;
use serde_json::Value;

pub fn run_error(error: BindingRunError) -> napi::Error {
    napi::Error::from_reason(format!("__ORCHEST_RUN_ERROR__:{}:{error}", error.code()))
}

#[napi(object)]
pub struct SessionOptions {
    pub sqlite_path: Option<String>,
    pub session_id: Option<String>,
    pub description: Option<Value>,
    pub durable_approval: Option<Value>,
    pub context: Option<Value>,
    pub observation: Option<Value>,
}

impl SessionOptions {
    pub fn into_binding(self) -> Result<BindingSessionOptions, BindingRunError> {
        BindingSessionOptions::new(self.sqlite_path, self.session_id)?
            .with_context(self.context)?
            .with_approval(self.durable_approval)?
            .with_inspection(self.description, self.observation)
    }
}

#[napi]
pub struct NativeRun {
    pub(crate) stream: Arc<BindingRunStream>,
}

impl Drop for NativeRun {
    fn drop(&mut self) {
        self.stream.stop_reading();
    }
}

#[napi]
impl NativeRun {
    #[napi]
    pub async fn reliable_input(&self, request: Value) -> napi::Result<Value> {
        let mut result = self.stream.reliable_input(request).await;
        preserve_integers(&mut result);
        Ok(result)
    }

    #[napi]
    pub async fn next_event(&self) -> napi::Result<Option<Value>> {
        let Some(event) = self.stream.next().await else {
            return Ok(None);
        };
        let converted = run_event_to_wire_value(&event).map(|mut v| {
            if v["request"]["kind"] == "durable_tool_approval" {
                preserve_integers(&mut v);
            }
            v
        });
        if converted.is_err() {
            self.stream.close().await;
        }
        converted
            .map(Some)
            .map_err(|error| napi::Error::from_reason(error.to_string()))
    }

    #[napi]
    pub async fn wait(&self) -> napi::Result<Value> {
        let event = self.stream.wait().await.map_err(run_error)?;
        run_event_to_wire_value(&event)
            .map(|mut v| {
                if v["request"]["kind"] == "durable_tool_approval" {
                    preserve_integers(&mut v);
                }
                v
            })
            .map_err(|error| napi::Error::from_reason(error.to_string()))
    }

    #[napi]
    pub async fn close(&self) {
        self.stream.close().await;
    }

    #[napi]
    pub async fn respond(&self, request_id: String, payload: Value) -> napi::Result<()> {
        self.stream
            .respond(request_id, payload)
            .await
            .map_err(run_error)
    }

    #[napi]
    pub fn capabilities(&self) -> napi::Result<Value> {
        serde_json::to_value(self.stream.capabilities())
            .map_err(|error| napi::Error::from_reason(error.to_string()))
    }

    #[napi]
    pub fn cancel(&self, reason: Option<String>, message: Option<String>) -> napi::Result<bool> {
        let cancellation =
            orchest::bindings::parse_binding_cancellation(reason.as_deref(), message)
                .map_err(napi::Error::from_reason)?;
        Ok(self.stream.cancel(cancellation))
    }
}

// napi's JSON conversion would round integers outside the safe JS range.
fn preserve_integers(value: &mut Value) {
    match value {
        Value::Array(a) => a.iter_mut().for_each(preserve_integers),
        Value::Object(m) => m.values_mut().for_each(preserve_integers),
        Value::Number(n)
            if n.as_u64().is_some_and(|v| v > 9_007_199_254_740_991)
                || n.as_i64().is_some_and(|v| v < -9_007_199_254_740_991) =>
        {
            *value = Value::String(n.to_string())
        }
        _ => {}
    }
}
#[napi]
pub async fn approval_session(
    session: SessionOptions,
    reply: Option<Value>,
) -> napi::Result<Value> {
    let mut result = session
        .into_binding()
        .map_err(run_error)?
        .approval_session(reply)
        .await;
    preserve_integers(&mut result);
    Ok(result)
}

#[napi]
pub async fn inspect_session(session: SessionOptions) -> napi::Result<Value> {
    let mut v = session
        .into_binding()
        .map_err(run_error)?
        .inspect()
        .await
        .map_err(run_error)?;
    preserve_integers(&mut v);
    Ok(v)
}

#[napi]
pub async fn reliable_input(session: SessionOptions, request: Value) -> napi::Result<Value> {
    let mut result = session
        .into_binding()
        .map_err(run_error)?
        .reliable_input(request)
        .await;
    preserve_integers(&mut result);
    Ok(result)
}

#[napi]
pub async fn read_results(session: SessionOptions, query: Value) -> napi::Result<String> {
    let mut result = session
        .into_binding()
        .map_err(run_error)?
        .read_results(query)
        .await;
    preserve_integers(&mut result);
    // Let JSON.parse create own data properties even for output keys like __proto__.
    Ok(result.to_string())
}
