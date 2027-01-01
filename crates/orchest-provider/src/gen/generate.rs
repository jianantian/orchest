//! One-shot generation for both SDKs. Dropping this future stops local
//! waiting only. The upstream service may still complete the job.

use std::time::Duration;

use crate::{gen, ProviderConfig};
use orchest_protocol::{ErrorCode, GenRequest, GenResult, GenStatus, Modality, ProtocolError};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Options {
    provider: String,
    model: String,
    output: String,
    service: Option<String>,
    #[serde(alias = "apiKey")]
    api_key: Option<String>,
    #[serde(alias = "apiKeyEnv")]
    api_key_env: Option<String>,
    #[serde(alias = "apiUrl")]
    api_url: Option<String>,
    #[serde(alias = "timeoutMs")]
    timeout_ms: Option<u32>,
    #[serde(flatten)]
    request: GenRequest,
}

fn invalid(message: &str) -> ProtocolError {
    ProtocolError::new(ErrorCode::InvalidRequest, message)
}

/// Submit once, then poll and fetch through the same adapter.
pub async fn generate(input: Value) -> Result<GenResult, ProtocolError> {
    let options: Options = serde_json::from_value(input).map_err(|_| {
        invalid("generation requires provider, model, output, prompt and valid options")
    })?;
    let output = match options.output.as_str() {
        "image" => Modality::Image,
        "video" => Modality::Video,
        "music" => Modality::Audio,
        _ => return Err(invalid("output must be image, video or music")),
    };
    if options.request.prompt.trim().is_empty() {
        return Err(invalid("prompt must not be empty"));
    }
    if options.request.music.is_some() && output != Modality::Audio {
        return Err(invalid("music parameters require music output"));
    }
    if !matches!(options.request.params, Value::Object(_) | Value::Null) {
        return Err(invalid("params must be an object"));
    }
    let timeout = options.timeout_ms.unwrap_or(300_000);
    if timeout == 0 {
        return Err(invalid("timeout must be positive"));
    }
    let cfg = ProviderConfig {
        api_key: options
            .api_key
            .or_else(|| options.api_key_env.and_then(|key| std::env::var(key).ok())),
        api_url: options.api_url,
        ..ProviderConfig::new(options.provider, options.model)
    };
    let wait = async {
        let adapter = gen::build(&cfg, output, options.service.as_deref())?;
        let handle = adapter.submit(options.request).await?;
        loop {
            match adapter.poll(&handle).await? {
                GenStatus::Done => return adapter.fetch(&handle).await,
                GenStatus::Pending | GenStatus::Running => {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                GenStatus::Failed => {
                    return Err(ProtocolError::new(
                        ErrorCode::ProviderTaskFailed,
                        "generation task failed",
                    ))
                }
                _ => {
                    return Err(ProtocolError::new(
                        ErrorCode::InvalidResponse,
                        "unknown generation task status",
                    ))
                }
            }
        }
    };
    tokio::time::timeout(Duration::from_millis(timeout.into()), wait)
        .await
        .unwrap_or_else(|_| {
            Err(ProtocolError::new(
                ErrorCode::Timeout,
                "generation wait timed out; upstream task may still be running",
            ))
        })
        .map_err(|error| error.with_provider(cfg.provider).with_model(cfg.model))
}
