use std::sync::{Arc, Mutex};

use bytes::Bytes;
use napi::bindgen_prelude::Buffer;
use napi::threadsafe_function::{ErrorStrategy, ThreadSafeCallContext, ThreadsafeFunction};
use napi::{Env, JsFunction, JsObject};
use napi_derive::napi;
use orchest::bindings::asr::{
    enqueue_finalize, finalize_unsupported, sdk_asr_event, select_asr_model, AsrMode,
};
use orchest_protocol::{
    AudioFormat, ErrorCode, Language, ProtocolError, SessionInput, StreamEvent,
    StreamingTranscribeRequest,
};
use orchest_provider::{ProviderConfig, Registry};
use tokio::sync::Notify;

#[napi(object)]
pub struct AsrStreamOptions {
    pub format: String,
    pub sample_rate: u32,
    pub language: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub api_key: Option<String>,
    pub api_key_env: Option<String>,
    pub api_url: Option<String>,
    pub context: Option<serde_json::Value>,
    pub options: Option<serde_json::Value>,
}

struct Completion {
    result: Mutex<Option<Result<(), String>>>,
    notify: Notify,
}

#[napi]
pub struct NativeAsrStream {
    cancellation: Option<orchest_protocol::StreamCancellation>,
    input: Arc<Mutex<Option<tokio::sync::mpsc::Sender<SessionInput>>>>,
    completion: Arc<Completion>,
    /// Whether the selected model honours `SessionInput::Finalize`.
    client_finalize: bool,
    provider: String,
    model: String,
}

#[napi]
impl NativeAsrStream {
    #[napi]
    pub async fn send_audio(&self, audio: Buffer) -> napi::Result<()> {
        if audio.is_empty() {
            return Err(napi::Error::from_reason("audio chunk cannot be empty"));
        }
        let sender = self
            .input
            .lock()
            .map_err(|_| napi::Error::from_reason("ASR session lock poisoned"))?
            .clone()
            .ok_or_else(|| napi::Error::from_reason("ASR session is finishing or closed"))?;
        sender
            .send(SessionInput::Audio(Bytes::copy_from_slice(&audio)))
            .await
            .map_err(|_| napi::Error::from_reason("ASR session input is closed"))
    }

    #[napi]
    pub async fn finalize(&self) -> napi::Result<()> {
        if let Some(error) = finalize_unsupported(self.client_finalize, &self.provider, &self.model)
        {
            return Err(super::error::protocol_error(error));
        }
        let sender = self
            .input
            .lock()
            .map_err(|_| napi::Error::from_reason("ASR session lock poisoned"))?
            .clone();
        enqueue_finalize(sender)
            .await
            .map_err(|error| napi::Error::from_reason(error.to_string()))
    }

    #[napi]
    pub fn cancel(&self) -> napi::Result<()> {
        if let Some(handle) = &self.cancellation {
            handle.cancel();
        }
        self.finish()
    }

    #[napi]
    pub fn finish(&self) -> napi::Result<()> {
        self.input
            .lock()
            .map_err(|_| napi::Error::from_reason("ASR session lock poisoned"))?
            .take();
        Ok(())
    }

    #[napi]
    pub async fn wait(&self) -> napi::Result<()> {
        loop {
            let notified = self.completion.notify.notified();
            if let Some(result) = self
                .completion
                .result
                .lock()
                .map_err(|_| napi::Error::from_reason("ASR completion lock poisoned"))?
                .clone()
            {
                return result.map_err(napi::Error::from_reason);
            }
            notified.await;
        }
    }
}

impl Drop for NativeAsrStream {
    fn drop(&mut self) {
        if let Ok(mut input) = self.input.lock() {
            input.take();
        }
    }
}

#[napi(js_name = "_startAsrStream")]
pub fn start_asr_stream(
    env: Env,
    input: AsrStreamOptions,
    on_event: JsFunction,
) -> napi::Result<JsObject> {
    let tsfn: ThreadsafeFunction<serde_json::Value, ErrorStrategy::Fatal> = on_event
        .create_threadsafe_function(0, |ctx: ThreadSafeCallContext<serde_json::Value>| {
            Ok(vec![ctx.env.to_js_value(&ctx.value)?])
        })?;
    env.execute_tokio_future(start(input, tsfn), |_, stream| Ok(stream))
}

async fn start(
    input: AsrStreamOptions,
    tsfn: ThreadsafeFunction<serde_json::Value, ErrorStrategy::Fatal>,
) -> napi::Result<NativeAsrStream> {
    let (provider, model) = match (input.provider, input.model) {
        // the model then comes from the catalog's `default_for_provider`
        (None, None) => ("aliyun".to_string(), None),
        (Some(provider), model) => (super::asr::validate_provider(provider)?, model),
        (None, Some(_)) => return Err(napi::Error::from_reason("model requires provider")),
    };
    let key = super::asr::resolve_key(
        input.api_key,
        input.api_key_env.as_deref(),
        super::asr::default_key_env(&provider),
        &provider,
    )?;
    let model = if let Some(model) = model {
        model
    } else {
        let registry = Registry::with_builtin();
        let rows = registry.asr().provider(provider.clone()).list();
        let descriptors: Vec<_> = rows.iter().map(|entry| &entry.descriptor).collect();
        let entry = select_asr_model(&descriptors, &provider, None, AsrMode::Streaming, None)
            .map(|index| rows[index])
            .map_err(super::error::protocol_error)?;
        entry.descriptor.model.to_string()
    };
    let handle = orchest_provider::asr::build(
        &ProviderConfig {
            provider: provider.clone(),
            model: model.clone(),
            api_key: Some(key),
            api_url: input.api_url,
            max_tokens: None,
            options: serde_json::Value::Null,
        },
        Some("streaming"),
    )
    .map_err(super::error::protocol_error)?;
    let client_finalize = handle.descriptor().client_finalize();
    let mut options = input.options.unwrap_or_else(|| serde_json::json!({}));
    if !options.is_object() {
        return Err(napi::Error::from_reason("options must be an object"));
    }
    options["sample_rate"] = serde_json::json!(input.sample_rate);
    if let Some(context) = input.context {
        validate_context(&context)?;
        options["context"] = context;
    }
    let realtime = handle
        .start_stream(StreamingTranscribeRequest {
            format: match input.format.as_str() {
                "ogg" => AudioFormat::Ogg,
                other => super::asr::parse_audio_format(other)?,
            },
            language: input.language.map(Language),
            options,
        })
        .await
        .map_err(super::error::protocol_error)?;
    let cancellation = realtime.events.cancellation_handle();
    let input_sender = Arc::new(Mutex::new(Some(realtime.input)));
    let completion = Arc::new(Completion {
        result: Mutex::new(None),
        notify: Notify::new(),
    });
    let input_task = Arc::clone(&input_sender);
    let completion_task = Arc::clone(&completion);
    tokio::spawn(async move {
        let mut events = realtime.events;
        let mut result = Ok(());
        while let Some(event) = events.next().await {
            let fatal_error = match &event {
                StreamEvent::Error {
                    error, fatal: true, ..
                } => Some(super::error::ProviderErrorData::from(error.clone()).encoded()),
                _ => None,
            };
            if let Some(value) = sdk_asr_event(&event) {
                if let Err(error) = tsfn.call_async::<()>(value).await {
                    result = Err(error.to_string());
                    break;
                }
            }
            if let Some(error) = fatal_error {
                result = Err(error);
                break;
            }
        }
        if result.is_ok() {
            match input_task.lock() {
                Ok(input) if input.is_some() => {
                    result = Err(super::error::ProviderErrorData::from(ProtocolError::new(
                        ErrorCode::ProviderStreamError,
                        "ASR event stream closed before finish",
                    ))
                    .encoded());
                }
                Err(_) => result = Err("ASR session lock poisoned".to_string()),
                _ => {}
            }
        }
        if let Ok(mut slot) = completion_task.result.lock() {
            *slot = Some(result);
        }
        completion_task.notify.notify_waiters();
    });
    Ok(NativeAsrStream {
        cancellation,
        input: input_sender,
        completion,
        client_finalize,
        provider,
        model,
    })
}

fn validate_context(context: &serde_json::Value) -> napi::Result<()> {
    let valid = context.as_array().is_some_and(|messages| {
        messages.iter().all(|message| {
            let role = message.get("role").and_then(serde_json::Value::as_str);
            let text = message.get("text").and_then(serde_json::Value::as_str);
            matches!(role, Some("user" | "assistant")) && text.is_some()
        })
    });
    if valid {
        Ok(())
    } else {
        Err(napi::Error::from_reason(
            "context must be an array of { role: 'user' | 'assistant', text: string } objects",
        ))
    }
}
