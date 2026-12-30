//! Streaming ASR catalog rows (Batch 1 / C1).
//!
//! Static `ModelRecord` table for WebSocket ASR dialects. Registry entries pin
//! `provider` + `model` from these rows; `from_provider_config` free functions
//! remain available for uncataloged passthrough.

use std::sync::LazyLock;

use orchest_protocol::{Capability, Modality};
use orchest_provider_core::catalog::{CatalogExt, ModelRecord, ModelStatus};

/// Stream-tier ASR models exposed for discovery and model-pinned registry entries.
pub static STREAM_ASR_MODELS: LazyLock<Vec<ModelRecord>> = LazyLock::new(|| {
    vec![
        // Source: docs/external/aliyun/asr/realtime/base.md
        // Deprecated 2026-10-29: aliyun support told the maintainer that
        // Fun-ASR Realtime is being retired. There is no public announcement
        // yet, so the docs/external mirror still lists it. The maintainer
        // also reports poor recognition quality on the Singapore
        // (dashscope-intl) endpoint, so it is not recommended there either.
        // The row stays
        // resolvable by id for 1.x (ADR-0003 D4 catalog rules) but is no
        // longer the provider default.
        ModelRecord {
            id: "aliyun/fun-asr-realtime",
            provider: "aliyun",
            model: "fun-asr-realtime",
            capability: Capability::Asr,
            display_name: "Fun-ASR Realtime",
            description: "阿里云 DashScope 实时语音识别（Fun-ASR），WebSocket inference 双工流式",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: true,
            duplex: true,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Deprecated,
            default_for_provider: false,
            pricing: None,
            voice_pricing: None,
            ext: CatalogExt::Asr(crate::asr::aliyun::CATALOG_EXT),
        },
        // Source: https://help.aliyun.com/zh/model-studio/fun-asr-client-events
        // Same inference-WS dialect as Fun-ASR (run-task/finish-task). Not
        // Qwen-ASR Realtime (`qwen3-asr-flash-realtime` on /api-ws/v1/realtime).
        ModelRecord {
            id: "aliyun/qwen-audio-3.1-asr-flash-streaming",
            provider: "aliyun",
            model: crate::asr::aliyun::DEFAULT_MODEL,
            capability: Capability::Asr,
            display_name: "Qwen-Audio 3.1 ASR Flash Streaming",
            description:
                "阿里云 DashScope Qwen-Audio 3.1 流式语音识别，inference WebSocket（run-task）方言",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: true,
            duplex: true,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Stable,
            default_for_provider: true,
            pricing: None,
            voice_pricing: None,
            ext: CatalogExt::Asr(crate::asr::aliyun::catalog_ext(
                orchest_provider_core::aliyun_asr::STREAMING,
            )),
        },
        ModelRecord {
            id: "aliyun/qwen-audio-3.1-asr-flash-message",
            provider: "aliyun",
            model: orchest_provider_core::aliyun_asr::MESSAGE,
            capability: Capability::Asr,
            display_name: "Qwen-Audio 3.1 ASR Flash Message",
            description:
                "阿里云 DashScope Qwen-Audio 3.1 语音输入与语音消息，支持中间结果和文本润色",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: true,
            duplex: true,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Stable,
            default_for_provider: false,
            pricing: None,
            voice_pricing: None,
            ext: CatalogExt::Asr(crate::asr::aliyun::catalog_ext(
                orchest_provider_core::aliyun_asr::MESSAGE,
            )),
        },
        ModelRecord {
            id: "aliyun/qwen-audio-3.0-asr-flash-streaming",
            provider: "aliyun",
            model: "qwen-audio-3.0-asr-flash-streaming",
            capability: Capability::Asr,
            display_name: "Qwen-Audio 3.0 ASR Flash Streaming",
            description:
                "阿里云 DashScope Qwen-Audio 3.0 流式语音识别，inference WebSocket（run-task）方言",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: true,
            duplex: true,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Stable,
            default_for_provider: false,
            pricing: None,
            voice_pricing: Some(crate::asr::aliyun::QWEN_STREAM_PRICE),
            ext: CatalogExt::Asr(crate::asr::aliyun::CATALOG_EXT),
        },
        // Source: docs/external/volceengine/asr.md
        ModelRecord {
            id: "volcengine/bigmodel",
            provider: "volcengine",
            model: "bigmodel",
            capability: Capability::Asr,
            display_name: "Volcengine Bigmodel ASR",
            description: "火山引擎 openspeech 大模型流式语音识别，WebSocket 双工二进制协议",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: true,
            duplex: true,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Stable,
            default_for_provider: true,
            pricing: None,
            voice_pricing: None,
            ext: CatalogExt::Asr(crate::asr::volcengine::CATALOG_EXT),
        },
        ModelRecord {
            id: "volcengine/seed-asr-realtime-2.0",
            provider: "volcengine",
            model: "seed-asr-realtime-2.0",
            capability: Capability::Asr,
            display_name: "Volcengine Seed Realtime 2.0 ASR",
            description: "火山引擎 实时语音识别，JSON WebSocket，手动提交或服务端 VAD",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: true,
            duplex: true,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Stable,
            default_for_provider: false,
            pricing: None,
            voice_pricing: None,
            ext: CatalogExt::Asr(crate::asr::volcengine_realtime::CATALOG_EXT),
        },
        // Source: docs/archive/iteration/v0_9_6/asr-provider-guide.md
        ModelRecord {
            id: "deepgram/nova-3",
            provider: "deepgram",
            model: "nova-3",
            capability: Capability::Asr,
            display_name: "Deepgram Nova-3",
            description: "Deepgram Nova-3 实时语音识别，WebSocket v1/listen 双工流式",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: true,
            duplex: true,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Stable,
            default_for_provider: true,
            pricing: None,
            voice_pricing: Some(crate::asr::deepgram::NOVA_3_PRICE),
            ext: CatalogExt::Asr(crate::asr::deepgram::CATALOG_EXT),
        },
        // Source: docs/archive/iteration/v0_9_6/asr-provider-guide.md
        ModelRecord {
            id: "soniox/stt-rt-v5",
            provider: "soniox",
            model: "stt-rt-v5",
            capability: Capability::Asr,
            display_name: "Soniox STT RT v5",
            description: "Soniox 实时多语种/语码转换语音识别，WebSocket 双工流式",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: true,
            duplex: true,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Stable,
            default_for_provider: true,
            pricing: None,
            voice_pricing: None,
            ext: CatalogExt::Asr(crate::asr::soniox::CATALOG_EXT),
        },
        // Source: docs/archive/iteration/v0_9_6/asr-provider-guide.md
        ModelRecord {
            id: "elevenlabs/scribe-v2-realtime",
            provider: "elevenlabs",
            model: "scribe-v2-realtime",
            capability: Capability::Asr,
            display_name: "ElevenLabs Scribe v2 Realtime",
            description: "ElevenLabs Scribe v2 实时语音识别，WebSocket 双工流式",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: true,
            duplex: true,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Stable,
            default_for_provider: true,
            pricing: None,
            voice_pricing: None,
            ext: CatalogExt::Asr(crate::asr::elevenlabs::CATALOG_EXT),
        },
    ]
});

/// Borrow the stream ASR catalog rows.
pub fn stream_asr_models() -> &'static [ModelRecord] {
    STREAM_ASR_MODELS.as_slice()
}
