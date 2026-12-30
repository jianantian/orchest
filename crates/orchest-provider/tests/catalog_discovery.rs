#![cfg(feature = "http")]

use orchest_protocol::Capability;
use orchest_provider::catalog::{find_model, find_model_for, list_models, ModelFilter};

#[test]
fn projected_chat_rows_have_non_empty_descriptions() {
    let rows: Vec<_> = list_models(ModelFilter {
        capability: Some(Capability::Chat),
        include_deprecated: true,
        ..Default::default()
    })
    .collect();
    assert!(!rows.is_empty());
    for r in rows {
        assert!(
            !r.description.trim().is_empty(),
            "empty description for {}",
            r.id
        );
    }
}

#[test]
fn chat_ids_are_unique_by_capability_provider_model() {
    use std::collections::HashSet;
    let mut seen = HashSet::new();
    for r in list_models(ModelFilter {
        include_deprecated: true,
        ..Default::default()
    }) {
        assert!(
            seen.insert((r.capability, r.provider, r.model)),
            "duplicate {:?}",
            (r.capability, r.provider, r.model)
        );
    }
}

#[test]
fn find_model_peels_openai_responses_protocol() {
    let hit = find_model("openai/responses/gpt-5.4")
        .expect("protocol-explicit id should resolve via ADR-0002");
    assert_eq!(hit.provider, "openai");
    assert_eq!(hit.model, "gpt-5.4");
    assert_eq!(hit.capability, Capability::Chat);
}

#[test]
fn find_model_for_disambiguates_capability() {
    // After Batch 1 Asr rows land this matters more; for Batch 0 assert Chat path.
    let hit = find_model_for("openai/gpt-5.4", Capability::Chat).expect("chat row");
    assert_eq!(hit.capability, Capability::Chat);
}

#[cfg(all(feature = "http", feature = "stream"))]
#[test]
fn discovery_lists_aliyun_streaming_asr_with_descriptions() {
    let rows: Vec<_> = list_models(ModelFilter {
        capability: Some(Capability::Asr),
        provider: Some("aliyun"),
        streaming: Some(true),
        ..Default::default()
    })
    .collect();
    let default = rows.iter().find(|r| r.default_for_provider).unwrap();
    assert_eq!(default.model, "qwen-audio-3.1-asr-flash-streaming");
    assert!(default.voice_pricing.is_none());
    let cfg = orchest_provider::ProviderConfig::new("aliyun", "").with_api_key("test");
    let adapter = orchest_provider::Registry::with_builtin()
        .asr()
        .provider("aliyun")
        .bidirectional()
        .build(&cfg)
        .unwrap();
    assert_eq!(adapter.model_name(), default.model);
    // the deprecated Fun-ASR Realtime row is hidden from default discovery
    assert!(rows.iter().all(|r| r.model != "fun-asr-realtime"));
    assert!(rows
        .iter()
        .any(|r| r.model == "qwen-audio-3.0-asr-flash-streaming"));
    let all: Vec<_> = list_models(ModelFilter {
        capability: Some(Capability::Asr),
        provider: Some("aliyun"),
        streaming: Some(true),
        include_deprecated: true,
        ..Default::default()
    })
    .collect();
    assert!(all.len() >= 2);
    for r in rows.iter().chain(&all) {
        assert!(!r.description.trim().is_empty());
    }
}

#[cfg(feature = "stream")]
#[test]
fn voice_catalog_and_registry_offer_the_same_capabilities() {
    use orchest_protocol::{AsrCapability, CapabilityExt, CapabilitySource};
    use orchest_provider::Registry;

    let registry = Registry::with_builtin();
    let filters = [
        AsrCapability::CommittedAppend,
        AsrCapability::ClientFinalize,
    ];
    let from_catalog: Vec<_> = list_models(ModelFilter {
        asr_capabilities: filters.to_vec(),
        ..Default::default()
    })
    .map(|row| (row.provider, row.model))
    .collect();
    let from_registry: Vec<_> = registry
        .asr()
        .asr_capabilities(filters)
        .list()
        .into_iter()
        .map(|entry| {
            (
                entry.descriptor.provider.as_ref(),
                entry.descriptor.model.as_ref(),
            )
        })
        .collect();
    assert_eq!(from_catalog, from_registry);
    assert_eq!(
        from_catalog,
        [("deepgram", "nova-3"), ("soniox", "stt-rt-v5")]
    );
    let speaker = registry
        .asr()
        .asr_capabilities([AsrCapability::Speaker])
        .select()
        .unwrap();
    assert_eq!(speaker.descriptor.provider, "assemblyai");
    assert_eq!(speaker.descriptor.source, CapabilitySource::Static);

    let tts = registry.tts().streaming().list();
    assert_eq!(tts.len(), 4);
    assert_eq!(registry.tts().bidirectional().list().len(), 4);
    for entry in tts {
        let descriptor = &entry.descriptor;
        let id = format!("{}/{}", descriptor.provider, descriptor.model);
        let row = find_model_for(&id, Capability::Tts).unwrap();
        assert!(row.streaming);
        assert!(row.duplex);
        let CapabilityExt::Tts(ext) = &descriptor.ext else {
            panic!("missing TTS capability details for {id}");
        };
        assert_eq!(ext["source"], "direct");
        assert_eq!(ext["flush"], true);
        assert_eq!(ext["cancel"], true);
        assert!(ext["protocol"]
            .as_str()
            .is_some_and(|name| !name.is_empty()));
        assert_eq!(
            serde_json::to_value(row.to_descriptor().ext).unwrap(),
            serde_json::to_value(&descriptor.ext).unwrap()
        );
    }
}

#[cfg(feature = "stream")]
#[tokio::test]
async fn voice_capabilities_are_checked_before_connecting() {
    use std::time::Duration;

    use orchest_protocol::{AudioFormat, ErrorCode, StreamingTranscribeRequest, SynthesizeRequest};
    use orchest_provider::{ProviderConfig, Registry};
    use serde_json::json;
    use tokio::net::TcpListener;
    use tokio::time::timeout;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let registry = Registry::with_builtin();
    let config = ProviderConfig {
        api_key: Some("test-key".into()),
        api_url: Some(format!("wss://{}", listener.local_addr().unwrap())),
        ..Default::default()
    };
    let adapter = registry.asr().id("deepgram/nova-3").build(&config).unwrap();
    let request = |options| StreamingTranscribeRequest {
        format: AudioFormat::Pcm16Le,
        language: None,
        options,
    };

    let error = adapter
        .start_stream(request(json!({"require_capabilities": ["speaker"]})))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::UnsupportedOption);

    let streaming = registry
        .asr()
        .id("aliyun/qwen-audio-3.1-asr-flash-streaming")
        .build(&config)
        .unwrap();
    for (opts, code) in [
        (
            json!({"require_capabilities":["disfluency_removal_enabled"]}),
            ErrorCode::UnsupportedOption,
        ),
        (
            json!({"require_capabilities":["vocabulary"], "vocabulary":{"x":6}}),
            ErrorCode::InvalidRequest,
        ),
    ] {
        assert_eq!(
            streaming
                .start_stream(request(opts))
                .await
                .unwrap_err()
                .code,
            code
        );
    }
    let mut conflict = request(json!({"language_hints":["zh","en"]}));
    conflict.language = Some(orchest_protocol::Language("zh".into()));
    assert_eq!(
        streaming.start_stream(conflict).await.unwrap_err().code,
        ErrorCode::InvalidRequest
    );

    let tts = registry
        .tts()
        .id("minimax/speech-2.8-hd")
        .build(&config)
        .unwrap();
    let error = tts
        .stream_synthesize(SynthesizeRequest {
            text: "hello world".into(),
            voice: Some("test-voice".into()),
            format: AudioFormat::Mp3,
            options: json!({"require_capabilities": ["words"]}),
        })
        .await
        .expect_err("TTS word alignment is unavailable");
    assert_eq!(error.code, ErrorCode::UnsupportedOption);

    assert!(timeout(Duration::from_millis(30), listener.accept())
        .await
        .is_err());

    let supported = tokio::spawn(async move {
        adapter
            .start_stream(request(
                json!({"require_capabilities": ["client_finalize"]}),
            ))
            .await
    });
    let (socket, _) = timeout(Duration::from_secs(5), listener.accept())
        .await
        .expect("a supported request should reach the transport")
        .unwrap();
    drop(socket);
    assert_eq!(
        supported.await.unwrap().unwrap_err().code,
        ErrorCode::ProviderStreamError
    );
}

#[cfg(feature = "stream")]
#[tokio::test]
async fn duplex_tts_rejects_conflicting_alignment_options_before_connecting() {
    use orchest_protocol::{AudioFormat, ErrorCode, TtsDuplexRequest};
    use orchest_provider::{ProviderConfig, Registry};
    use serde_json::json;

    let registry = Registry::with_builtin();
    let config = ProviderConfig::default()
        .with_api_key("test-key")
        .with_api_url("invalid-transport");
    for entry in registry.tts().bidirectional().list() {
        let adapter = entry.instantiate(&config).unwrap();
        assert_eq!(adapter.model_name(), entry.descriptor.model.as_ref());
        let mut options = json!({"require_capabilities":["words"]});
        match adapter.provider_name() {
            "aliyun" => options["word_timestamp_enabled"] = json!(false),
            "volcengine" => options["audio_params"] = json!({"enable_subtitle":false}),
            "minimax" => options["subtitle_type"] = json!("sentence"),
            _ => panic!("unverified TTS model"),
        }
        let request = TtsDuplexRequest {
            voice: "test".into(),
            format: AudioFormat::Mp3,
            options,
        };
        assert_eq!(
            adapter.start_duplex_stream(request).await.unwrap_err().code,
            ErrorCode::UnsupportedOption,
        );
    }
}

#[cfg(feature = "stream")]
#[test]
fn volcengine_realtime_is_opt_in_and_model_pinned() {
    use orchest_provider::{ProviderConfig, Registry};

    let registry = Registry::with_builtin();
    let defaults: Vec<_> = registry
        .asr()
        .provider("volcengine")
        .list()
        .into_iter()
        .filter(|entry| entry.descriptor.default_for_provider)
        .map(|entry| entry.descriptor.model.to_string())
        .collect();
    assert_eq!(defaults, ["bigmodel"]);
    let config = ProviderConfig::new("volcengine", "bigmodel").with_api_key("test");
    let adapter = registry
        .asr()
        .id("volcengine/seed-asr-realtime-2.0")
        .build(&config)
        .unwrap();
    assert_eq!(adapter.model_name(), "seed-asr-realtime-2.0");
    assert!(adapter.descriptor().client_finalize());
    let legacy =
        orchest_provider::asr::build(&config.with_api_url("wss://example.org"), Some("streaming"))
            .unwrap();
    assert_eq!(legacy.model_name(), "bigmodel");
    assert!(!legacy.descriptor().client_finalize());
}

#[cfg(feature = "stream")]
#[test]
fn duplex_validator_preserves_the_unit_result_and_consumes_requirements() {
    use orchest_provider::catalog::{CatalogExt, TtsCatalogExt};
    use serde_json::json;
    let row = find_model_for("minimax/speech-2.8-hd", Capability::Tts).unwrap();
    let CatalogExt::Tts(ext) = &row.ext else {
        panic!("missing TTS catalog extension")
    };
    let ext: &TtsCatalogExt = ext;
    let mut options = json!({"require_capabilities":["words"],"speed":1});
    let () = ext.validate_duplex_options(&mut options).unwrap();
    assert_eq!(options, json!({"speed":1}));
    let mut unknown = json!({"require_capabilities":["unsupported"]});
    assert!(ext.validate_duplex_options(&mut unknown).is_err());
}

#[cfg(feature = "stream")]
#[test]
fn aliyun_message_and_batch_flash_are_explicit_unpriced_choices() {
    let registry = orchest_provider::Registry::with_builtin();
    let cfg = orchest_provider::ProviderConfig::new("aliyun", "").with_api_key("test");
    for (model, streaming) in [
        ("qwen-audio-3.1-asr-flash-message", true),
        ("qwen-audio-3.1-asr-flash", false),
    ] {
        let id = format!("aliyun/{model}");
        let row = find_model_for(&id, Capability::Asr).unwrap();
        assert_eq!(row.streaming, streaming);
        assert_eq!(row.duplex, streaming);
        assert!(!row.default_for_provider);
        assert!(row.voice_pricing.is_none());
        let adapter = registry.asr().id(&id).build(&cfg).unwrap();
        assert_eq!(adapter.model_name(), model);
        assert_eq!(adapter.descriptor().streaming, streaming);
    }
}

#[cfg(feature = "stream")]
#[test]
fn qwen_31_capabilities_match_catalog_filters_and_live_descriptors() {
    use orchest_protocol::AsrCapability::*;
    let registry = orchest_provider::Registry::with_builtin();
    let cfg = orchest_provider::ProviderConfig::new("aliyun", "").with_api_key("test");
    for (suffix, streaming, message) in [
        ("", false, false),
        ("-streaming", true, false),
        ("-message", true, true),
    ] {
        let id = format!("aliyun/qwen-audio-3.1-asr-flash{suffix}");
        let row = find_model_for(&id, Capability::Asr).unwrap();
        let descriptor = registry.asr().id(&id).build(&cfg).unwrap().descriptor();
        for (capability, expected) in [
            (Vocabulary, true),
            (VocabularyId, true),
            (LanguageHints, true),
            (Context, true),
            (VadModel, streaming),
            (SpeechNoiseThreshold, streaming),
            (MaxSentenceSilence, streaming),
            (IntermediateResultEnabled, message),
            (DisfluencyRemovalEnabled, message),
            (ServerEndpointing, streaming),
            (ClientFinalize, false),
        ] {
            assert_eq!(row.to_descriptor().supports_asr(capability), expected);
            assert_eq!(descriptor.supports_asr(capability), expected);
        }
    }
    let rows: Vec<_> = list_models(ModelFilter {
        provider: Some("aliyun"),
        asr_capabilities: vec![DisfluencyRemovalEnabled],
        ..Default::default()
    })
    .map(|row| row.model)
    .collect();
    assert_eq!(rows, ["qwen-audio-3.1-asr-flash-message"]);
}
