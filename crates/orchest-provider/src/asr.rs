//! Construct an explicitly addressed ASR adapter without model discovery.

use crate::ProviderConfig;
use orchest_protocol::{Asr, ErrorCode, ProtocolError};

type Factory = fn(&ProviderConfig) -> Result<Box<dyn Asr>, ProtocolError>;

#[derive(Clone)]
struct Endpoint {
    provider: &'static str,
    service: &'static str,
    factory: Option<Factory>,
}

const ENDPOINTS: &[Endpoint] = &[
    Endpoint {
        provider: "aliyun",
        service: "streaming",
        #[cfg(feature = "stream")]
        factory: Some(orchest_provider_stream::aliyun_streaming_asr),
        #[cfg(not(feature = "stream"))]
        factory: None,
    },
    Endpoint {
        provider: "aliyun",
        service: "batch",
        #[cfg(feature = "http")]
        factory: Some(orchest_provider_http::aliyun_batch_asr),
        #[cfg(not(feature = "http"))]
        factory: None,
    },
    Endpoint {
        provider: "assemblyai",
        service: "batch",
        #[cfg(feature = "http")]
        factory: Some(orchest_provider_http::assemblyai_batch_asr),
        #[cfg(not(feature = "http"))]
        factory: None,
    },
    Endpoint {
        provider: "speechmatics",
        service: "batch",
        #[cfg(feature = "http")]
        factory: Some(orchest_provider_http::speechmatics_batch_asr),
        #[cfg(not(feature = "http"))]
        factory: None,
    },
    Endpoint {
        provider: "volcengine",
        service: "streaming",
        #[cfg(feature = "stream")]
        factory: Some(orchest_provider_stream::volcengine_streaming_asr),
        #[cfg(not(feature = "stream"))]
        factory: None,
    },
    Endpoint {
        provider: "deepgram",
        service: "streaming",
        #[cfg(feature = "stream")]
        factory: Some(orchest_provider_stream::deepgram_streaming_asr),
        #[cfg(not(feature = "stream"))]
        factory: None,
    },
    Endpoint {
        provider: "soniox",
        service: "streaming",
        #[cfg(feature = "stream")]
        factory: Some(orchest_provider_stream::soniox_streaming_asr),
        #[cfg(not(feature = "stream"))]
        factory: None,
    },
    Endpoint {
        provider: "elevenlabs",
        service: "streaming",
        #[cfg(feature = "stream")]
        factory: Some(orchest_provider_stream::elevenlabs_streaming_asr),
        #[cfg(not(feature = "stream"))]
        factory: None,
    },
];

/// Use the supplied model verbatim. Omit the service only for single-service providers.
pub fn build(cfg: &ProviderConfig, service: Option<&str>) -> Result<Box<dyn Asr>, ProtocolError> {
    let factory = resolve(ENDPOINTS, cfg, service)?;
    #[cfg(all(feature = "http", feature = "stream"))]
    if let (None, Some(mode)) = (&cfg.api_url, service) {
        use std::collections::HashSet;
        use std::sync::LazyLock;
        static MODES: LazyLock<HashSet<(&str, &str, bool)>> = LazyLock::new(|| {
            orchest_provider_http::catalog::http_asr_models()
                .iter()
                .chain(orchest_provider_stream::catalog::stream_asr_models())
                .map(|row| (row.provider, row.model, row.streaming))
                .collect()
        });
        let key = |streaming| (cfg.provider.as_str(), cfg.model.as_str(), streaming);
        let streaming = mode == "streaming";
        if MODES.contains(&key(!streaming)) && !MODES.contains(&key(streaming)) {
            return Err(wrong_operation(
                cfg,
                if streaming { "batch" } else { "streaming" },
            ));
        }
    }
    factory(cfg)
}

fn wrong_operation(cfg: &ProviderConfig, available: &str) -> ProtocolError {
    let api = if available == "batch" {
        "transcribe"
    } else {
        "start_asr_stream"
    };
    ProtocolError::new(
        ErrorCode::UnsupportedOperation,
        format!("Use {api} for {} ASR with {}", available, cfg.provider),
    )
    .with_provider(&cfg.provider)
    .with_model(&cfg.model)
}

fn resolve(
    endpoints: &[Endpoint],
    cfg: &ProviderConfig,
    service: Option<&str>,
) -> Result<Factory, ProtocolError> {
    for (name, value) in [
        ("provider", Some(cfg.provider.as_str())),
        ("model", Some(cfg.model.as_str())),
        ("service", service),
    ] {
        if value.is_some_and(|v| v.trim().is_empty()) {
            return Err(ProtocolError::new(
                ErrorCode::InvalidRequest,
                format!("ASR requires a non-empty {name}"),
            ));
        }
    }
    let error = |message| {
        ProtocolError::new(ErrorCode::NoMatchingProvider, message).with_provider(&cfg.provider)
    };
    let mut matches = endpoints.iter().filter(|endpoint| {
        endpoint.provider == cfg.provider && service.is_none_or(|name| name == endpoint.service)
    });
    let first = matches.next().ok_or_else(|| {
        if matches!(service, Some("batch" | "streaming")) {
            if let Some(other) = endpoints.iter().find(|e| e.provider == cfg.provider) {
                return wrong_operation(cfg, other.service);
            }
        }
        error(format!(
            "No {} ASR endpoint for {}",
            service.unwrap_or("matching"),
            cfg.provider
        ))
    })?;
    if let Some(second) = matches.next() {
        let mut names = vec![first.service, second.service];
        names.extend(matches.map(|endpoint| endpoint.service));
        return Err(crate::registry::ambiguous_service(cfg, "asr", names));
    }
    first.factory.ok_or_else(|| {
        error(format!(
            "ASR {}/{} requires feature `{}`",
            first.provider,
            first.service,
            if first.service == "batch" {
                "http"
            } else {
                "stream"
            }
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unexpected(_: &ProviderConfig) -> Result<Box<dyn Asr>, ProtocolError> {
        panic!("resolution must not call a factory")
    }

    #[test]
    fn service_disambiguates_without_constructing_candidates() {
        let cfg = ProviderConfig::new("aliyun", "private-deployment");
        let endpoints = [
            Endpoint {
                provider: "aliyun",
                service: "other",
                factory: Some(unexpected),
            },
            Endpoint {
                provider: "aliyun",
                service: "streaming",
                factory: Some(unexpected),
            },
        ];
        let error = resolve(&endpoints, &cfg, None).unwrap_err();
        assert_eq!(error.code, ErrorCode::NoMatchingProvider);
        assert_eq!(
            error.diagnostic_metadata,
            serde_json::json!({
                "reason": "ambiguous_service", "operation": "asr", "services": ["other", "streaming"],
            })
        );
        assert!(resolve(&endpoints, &cfg, Some("other")).is_ok());
        assert!(resolve(&endpoints, &cfg, Some("missing")).is_err());
    }

    #[cfg(all(feature = "stream", feature = "http"))]
    #[test]
    fn known_models_only_constrain_default_endpoints() {
        for (model, operation) in [
            ("qwen-audio-3.1-asr-flash-message", "batch"),
            ("qwen-audio-3.1-asr-flash", "streaming"),
            ("qwen-audio-3.0-asr-flash-streaming", "batch"),
            ("qwen-audio-3.0-asr-flash", "streaming"),
        ] {
            let cfg = ProviderConfig::new("aliyun", model).with_api_key("test");
            let err = build(&cfg, Some(operation)).err().unwrap();
            assert_eq!(err.code, ErrorCode::UnsupportedOperation);
            let custom = cfg.with_api_url("https://private.invalid");
            assert_eq!(build(&custom, Some(operation)).unwrap().model_name(), model);
        }
        let cfg = ProviderConfig::new("deepgram", "nova-3").with_api_key("test");
        let err = build(&cfg, Some("batch")).err().unwrap();
        assert_eq!(err.code, ErrorCode::UnsupportedOperation);
        assert!(err.message.contains("start_asr_stream"));
    }

    #[test]
    fn rejects_wrong_provider_and_empty_model() {
        assert!(build(&ProviderConfig::new("unknown", "private"), None).is_err());
        assert!(build(&ProviderConfig::new("aliyun", "  "), None).is_err());
    }

    #[cfg(feature = "stream")]
    #[test]
    fn builtin_build_does_not_modify_custom_registry() {
        let custom = crate::Registry::new();
        let cfg = ProviderConfig::new("aliyun", "private-deployment").with_api_key("test");
        assert!(build(&cfg, Some("streaming")).is_ok());
        assert!(custom.asr().list().is_empty());
    }

    #[cfg(feature = "stream")]
    #[test]
    #[ignore = "run with --release --ignored --nocapture"]
    fn compare_build_cost() {
        use std::{hint::black_box, time::Instant};
        let cfg = ProviderConfig::new("aliyun", "qwen-audio-3.0-asr-flash-streaming")
            .with_api_key("test");
        let registry = crate::Registry::with_builtin();
        use orchest_protocol::{Capability, CapabilityDescriptor};
        let mut expanded = crate::Registry::with_builtin();
        let count = expanded.asr().list().len();
        for index in 0..9 * count {
            expanded.register_asr(crate::Entry::new(
                CapabilityDescriptor::new("aliyun", format!("extra-{index}"), Capability::Asr),
                unexpected,
            ));
        }
        assert_eq!(expanded.asr().list().len(), 10 * count);
        let measure = |label: &str, operation: &dyn Fn()| {
            for _ in 0..100 {
                operation();
            }
            let mut samples = [0u128; 30];
            for sample in &mut samples {
                let start = Instant::now();
                for _ in 0..1000 {
                    operation();
                }
                *sample = start.elapsed().as_nanos() / 1000;
            }
            samples.sort_unstable();
            eprintln!("{label}: median {} ns, p95 {} ns", samples[15], samples[28]);
        };
        measure("cold", &|| {
            black_box(
                crate::Registry::with_builtin()
                    .asr()
                    .provider("aliyun")
                    .id("aliyun/qwen-audio-3.0-asr-flash-streaming")
                    .build(&cfg)
                    .unwrap(),
            );
        });
        measure("hot", &|| {
            black_box(
                registry
                    .asr()
                    .provider("aliyun")
                    .id("aliyun/qwen-audio-3.0-asr-flash-streaming")
                    .build(&cfg)
                    .unwrap(),
            );
        });
        measure("direct", &|| {
            black_box(build(black_box(&cfg), Some("streaming")).unwrap());
        });
        measure("hot with 10x model records", &|| {
            black_box(
                expanded
                    .asr()
                    .provider("aliyun")
                    .id("aliyun/qwen-audio-3.0-asr-flash-streaming")
                    .build(&cfg)
                    .unwrap(),
            );
        });
        measure("direct with 10x model records", &|| {
            black_box(build(black_box(&cfg), Some("streaming")).unwrap());
        });
    }

    #[cfg(feature = "stream")]
    #[test]
    fn preserves_model_identity() {
        for model in ["qwen-audio-3.0-asr-flash-streaming", "private-deployment"] {
            let cfg = ProviderConfig::new("aliyun", model).with_api_key("test");
            assert_eq!(build(&cfg, Some("streaming")).unwrap().model_name(), model);
        }
    }

    #[cfg(not(feature = "stream"))]
    #[test]
    fn missing_feature_is_actionable() {
        let cfg = ProviderConfig::new("aliyun", "private");
        assert!(build(&cfg, Some("streaming"))
            .err()
            .unwrap()
            .message
            .contains("stream"));
    }
}
