//! `orchest-provider-stream` — WebSocket wire dialects (the WS weight tier).
//!
//! **Internal crate — not for direct use.** It is published only because
//! `orchest-provider` depends on it; its API carries no SemVer guarantee and
//! `orchest-provider` pins it to an exact version (ADR-0003 D2). Depend on
//! `orchest-provider` instead.
//!
//! Houses the openspeech binary protocol (shared by Volcengine asr/tts/omni),
//! minimax-ws TTS, the per-vendor streaming-ASR dialects, and the omni
//! `RealtimeSession` impl — the absorbed `agent-runtime-realtime-providers`
//! (Issue 006). The entry-producing functions below register each dialect through
//! the wall; every WS `Asr`/`Tts` factory is synchronous (the handshake is
//! deferred to the streaming call), while omni's `spawn_live` bridges the
//! sync-factory / async-connect gap.

pub mod asr;
pub mod catalog;
pub mod fixture;
pub mod metering;
pub mod omni;
pub mod openspeech;
pub mod transport;
pub mod tts;

use orchest_protocol::{Asr, ErrorCode, ProtocolError, RealtimeSession, Tts};
use orchest_provider_core::registry::Entry;

pub fn volcengine_streaming_asr(
    cfg: &orchest_provider_core::registry::ProviderConfig,
) -> Result<Box<dyn Asr>, ProtocolError> {
    if cfg.model == asr::volcengine_realtime::MODEL {
        return asr::volcengine_realtime::build(cfg);
    }
    Ok(Box::new(asr::volcengine::from_provider_config(cfg)?))
}

pub fn deepgram_streaming_asr(
    cfg: &orchest_provider_core::registry::ProviderConfig,
) -> Result<Box<dyn Asr>, ProtocolError> {
    Ok(Box::new(asr::deepgram::from_provider_config(cfg)?))
}

pub fn soniox_streaming_asr(
    cfg: &orchest_provider_core::registry::ProviderConfig,
) -> Result<Box<dyn Asr>, ProtocolError> {
    Ok(Box::new(asr::soniox::from_provider_config(cfg)?))
}

pub fn elevenlabs_streaming_asr(
    cfg: &orchest_provider_core::registry::ProviderConfig,
) -> Result<Box<dyn Asr>, ProtocolError> {
    Ok(Box::new(asr::elevenlabs::from_provider_config(cfg)?))
}

pub fn aliyun_streaming_asr(
    cfg: &orchest_provider_core::registry::ProviderConfig,
) -> Result<Box<dyn Asr>, ProtocolError> {
    Ok(Box::new(asr::aliyun::from_provider_config(cfg)?))
}

/// Streaming + WS-backed one-shot ASR dialects. Entries are expanded 1:1 from
/// the stream ASR catalog; each factory pins `provider`/`model` onto the
/// runtime config while dialect free functions still accept uncataloged models.
#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (matches the workspace error convention)
pub fn asr_entries() -> Vec<Entry<Box<dyn Asr>>> {
    catalog::asr::stream_asr_models()
        .iter()
        .map(|rec| {
            let model = rec.model;
            let provider = rec.provider;
            Entry::new(rec.to_descriptor(), move |cfg| {
                let mut pinned = cfg.clone();
                pinned.provider = provider.to_string();
                pinned.model = model.to_string();
                match provider {
                    "aliyun" => aliyun_streaming_asr(&pinned),
                    "volcengine" => volcengine_streaming_asr(&pinned),
                    "deepgram" => deepgram_streaming_asr(&pinned),
                    "soniox" => soniox_streaming_asr(&pinned),
                    "elevenlabs" => elevenlabs_streaming_asr(&pinned),
                    other => Err(ProtocolError::new(
                        ErrorCode::UnknownProvider,
                        format!("no stream ASR dialect for {other}"),
                    )),
                }
            })
        })
        .collect()
}

/// Streaming + WS-backed TTS dialects (openspeech, minimax-ws). The Volcengine
/// openspeech unidirectional TTS dialect is registered here; like ASR,
/// construction is synchronous (the handshake is deferred to the synthesize
/// calls), so it fits the sync factory.
#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (matches the workspace error convention)
pub fn tts_entries() -> Vec<Entry<Box<dyn Tts>>> {
    catalog::stream_tts_models()
        .iter()
        .map(|rec| {
            Entry::new(rec.to_descriptor(), move |cfg| {
                let mut pinned = cfg.clone();
                pinned.provider = rec.provider.into();
                pinned.model = rec.model.into();
                let cfg = &pinned;
                let handle: Box<dyn Tts> = match rec.provider {
                    "volcengine" => Box::new(tts::volcengine::from_provider_config(cfg)?),
                    "minimax" => Box::new(tts::minimax::from_provider_config(cfg)?),
                    "aliyun" => Box::new(tts::aliyun::from_provider_config(cfg)?),
                    other => {
                        return Err(ProtocolError::new(
                            ErrorCode::UnknownProvider,
                            format!("no stream TTS dialect for {other}"),
                        ))
                    }
                };
                Ok(handle)
            })
        })
        .collect()
}

/// Omni full-duplex realtime sessions (Volcengine openspeech). The factory is
/// sync but the omni connect is async, so `spawn_live` spawns a connect-then-run
/// task and hands back the session immediately; a connect failure surfaces as a
/// fatal `Error` on `events()`.
#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context (matches the workspace error convention)
pub fn realtime_entries() -> Vec<Entry<Box<dyn RealtimeSession>>> {
    vec![Entry::new(omni::entry_descriptor(), |cfg| {
        Ok(Box::new(omni::from_provider_config(cfg)?) as Box<dyn RealtimeSession>)
    })]
}
