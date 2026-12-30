//! Batch/REST ASR catalog rows (Batch 1 / C1).
//!
//! Static `ModelRecord` table for HTTP one-shot ASR dialects. Registry entries
//! pin `provider` + `model` from these rows; `from_provider_config` free functions
//! remain available for uncataloged passthrough.

use std::sync::LazyLock;

use orchest_protocol::{Capability, Modality};
use orchest_provider_core::catalog::{CatalogExt, ModelRecord, ModelStatus};

/// HTTP-tier batch ASR models exposed for discovery and model-pinned registry entries.
pub static HTTP_ASR_MODELS: LazyLock<Vec<ModelRecord>> = LazyLock::new(|| {
    vec![
        ModelRecord {
            id: "aliyun/qwen-audio-3.0-asr-flash",
            provider: "aliyun",
            model: "qwen-audio-3.0-asr-flash",
            capability: Capability::Asr,
            display_name: "Qwen Audio 3.0 ASR Flash",
            description: "阿里云 DashScope Qwen Audio 3.0 同步 HTTP 语音识别",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: false,
            duplex: false,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Stable,
            default_for_provider: false,
            pricing: None,
            voice_pricing: Some(crate::asr::aliyun::QWEN_BATCH_PRICE),
            ext: CatalogExt::Asr(crate::asr::aliyun::CATALOG_EXT),
        },
        ModelRecord {
            id: "aliyun/qwen-audio-3.1-asr-flash",
            provider: "aliyun",
            model: orchest_provider_core::aliyun_asr::BATCH,
            capability: Capability::Asr,
            display_name: "Qwen Audio 3.1 ASR Flash",
            description: "阿里云 DashScope Qwen Audio 3.1 同步 HTTP 语音识别",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: false,
            duplex: false,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Stable,
            default_for_provider: false,
            pricing: None,
            voice_pricing: None,
            ext: CatalogExt::Asr(crate::asr::aliyun::catalog_ext(
                orchest_provider_core::aliyun_asr::BATCH,
            )),
        },
        ModelRecord {
            id: "aliyun/fun-asr-flash-2026-06-15",
            provider: "aliyun",
            model: "fun-asr-flash-2026-06-15",
            capability: Capability::Asr,
            display_name: "Fun ASR Flash 2026-06-15",
            description: "阿里云 DashScope Fun ASR Flash 同步 HTTP 语音识别",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: false,
            duplex: false,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Stable,
            default_for_provider: false,
            pricing: None,
            voice_pricing: None,
            ext: CatalogExt::Asr(crate::asr::aliyun::CATALOG_EXT),
        },
        // Source: docs/archive/iteration/v0_9_6/asr-provider-guide.md
        ModelRecord {
            id: "assemblyai/universal",
            provider: "assemblyai",
            model: "universal",
            capability: Capability::Asr,
            display_name: "AssemblyAI Universal",
            description: "AssemblyAI Universal 批量语音识别，REST submit+poll 一次性转写",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: false,
            duplex: false,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Stable,
            default_for_provider: true,
            pricing: None,
            voice_pricing: None,
            ext: CatalogExt::Asr(crate::asr::assemblyai::CATALOG_EXT),
        },
        // Source: docs/archive/iteration/v0_9_6/asr-provider-guide.md
        ModelRecord {
            id: "speechmatics/enhanced",
            provider: "speechmatics",
            model: "enhanced",
            capability: Capability::Asr,
            display_name: "Speechmatics Enhanced",
            description:
                "Speechmatics Enhanced 批量语音识别，REST multipart submit+poll 一次性转写",
            input_modalities: vec![Modality::Audio],
            output_modalities: vec![Modality::Text],
            streaming: false,
            duplex: false,
            interruptible: false,
            tools: false,
            thinking: false,
            status: ModelStatus::Stable,
            default_for_provider: true,
            pricing: None,
            voice_pricing: None,
            ext: CatalogExt::Asr(crate::asr::speechmatics::CATALOG_EXT),
        },
    ]
});

/// Borrow the HTTP ASR catalog rows.
pub fn http_asr_models() -> &'static [ModelRecord] {
    HTTP_ASR_MODELS.as_slice()
}
