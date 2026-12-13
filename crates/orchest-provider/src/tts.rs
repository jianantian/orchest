//! Resolve a TTS selection against the provider registry.

use orchest_protocol::{
    AudioFormat, ErrorCode, EventStream, ProtocolError, SynthesizeRequest, SynthesizeResult, Tts,
    TtsDuplexHandle, TtsDuplexRequest,
};
use serde::Deserialize;
use serde_json::Value;

use crate::{ProviderConfig, Registry};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsOptions {
    provider: String,
    model: Option<String>,
    voice: String,
    format: AudioFormat,
    api_key: Option<String>,
    api_key_env: Option<String>,
    api_url: Option<String>,
    #[serde(default)]
    provider_options: Value,
    #[serde(default)]
    options: Value,
}

impl TtsOptions {
    /// Decode the common wire options and leave provider-specific validation
    /// to the selected adapter.
    #[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context
    pub fn parse(value: Value) -> Result<Self, ProtocolError> {
        serde_json::from_value(value)
            .map_err(|error| ProtocolError::new(ErrorCode::InvalidRequest, error.to_string()))
    }

    #[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context
    fn adapter(&self) -> Result<Box<dyn Tts>, ProtocolError> {
        let model = match &self.model {
            Some(model) if model.contains('/') => {
                return Err(ProtocolError::new(
                    ErrorCode::InvalidRequest,
                    "model must be a bare id",
                ))
            }
            Some(model) => model.clone(),
            None => Registry::with_builtin()
                .tts()
                .provider(&self.provider)
                .select()
                .map_err(|error| error.with_provider(&self.provider))?
                .descriptor
                .model
                .to_string(),
        };
        let default_env = match self.provider.as_str() {
            "aliyun" => "DASHSCOPE_API_KEY",
            "minimax" => "MINIMAX_API_KEY",
            "volcengine" => "VOLCENGINE_TTS_API_KEY",
            _ => "",
        };
        let key_env = self.api_key_env.as_deref().unwrap_or(default_env);
        let key = self
            .api_key
            .clone()
            .or_else(|| std::env::var(key_env).ok())
            .filter(|key| !key.is_empty());
        let config = ProviderConfig {
            provider: self.provider.clone(),
            model,
            api_key: key,
            api_url: self.api_url.clone(),
            options: self.provider_options.clone(),
            ..Default::default()
        };
        build(&config).map_err(|error| {
            error
                .with_provider(config.provider)
                .with_model(config.model)
        })
    }

    fn request(self, text: String) -> SynthesizeRequest {
        SynthesizeRequest {
            text,
            voice: Some(self.voice),
            format: self.format,
            options: self.options,
        }
    }

    pub async fn synthesize(self, text: String) -> Result<SynthesizeResult, ProtocolError> {
        self.adapter()?.synthesize(self.request(text)).await
    }

    pub async fn stream_synthesize(self, text: String) -> Result<EventStream, ProtocolError> {
        self.adapter()?.stream_synthesize(self.request(text)).await
    }

    pub async fn start_duplex(self) -> Result<TtsDuplexHandle, ProtocolError> {
        self.adapter()?
            .start_duplex_stream(TtsDuplexRequest {
                voice: self.voice,
                format: self.format,
                options: self.options,
            })
            .await
    }
}

pub fn build(
    cfg: &crate::ProviderConfig,
) -> Result<Box<dyn orchest_protocol::Tts>, orchest_protocol::ProtocolError> {
    use orchest_protocol::{ErrorCode, ProtocolError};
    if cfg.model.trim().is_empty() {
        return Err(ProtocolError::new(
            ErrorCode::InvalidRequest,
            "model must not be empty",
        ));
    }
    match cfg.provider.as_str() {
        #[cfg(feature = "stream")]
        "volcengine" => Ok(Box::new(
            orchest_provider_stream::tts::volcengine::from_provider_config(cfg)?,
        )),
        #[cfg(feature = "stream")]
        "minimax" => Ok(Box::new(
            orchest_provider_stream::tts::minimax::from_provider_config(cfg)?,
        )),
        #[cfg(feature = "stream")]
        "aliyun" => Ok(Box::new(
            orchest_provider_stream::tts::aliyun::from_provider_config(cfg)?,
        )),
        _ => Err(ProtocolError::new(
            ErrorCode::NoMatchingProvider,
            "No enabled tts endpoint for provider",
        )
        .with_provider(&cfg.provider)),
    }
}

#[cfg(all(test, feature = "stream"))]
mod tests {
    use super::*;
    use orchest_protocol::{CapabilityExt, ErrorCode};
    use serde_json::json;

    #[tokio::test]
    async fn unknown_models_reject_unverified_capabilities_before_connecting() {
        for provider in ["aliyun", "minimax", "volcengine"] {
            let cfg = ProviderConfig::new(provider, "private/vNext")
                .with_api_key("fixture")
                .with_api_url("wss://127.0.0.1:1");
            let adapter = build(&cfg).unwrap();
            let CapabilityExt::Tts(ext) = adapter.descriptor().ext else {
                panic!("missing TTS capabilities")
            };
            for capability in ["words", "flush"] {
                assert_eq!(ext[capability], false);
                let error = adapter
                    .start_duplex_stream(TtsDuplexRequest {
                        voice: "fixture".into(),
                        format: AudioFormat::Mp3,
                        options: json!({"require_capabilities":[capability]}),
                    })
                    .await
                    .err()
                    .unwrap();
                assert_eq!(error.code, ErrorCode::UnsupportedOption);
                assert!(error.message.contains(capability));
            }
        }
    }
}
