//! Record a live streaming-ASR session as a contract-test fixture
//! (`tests/fixtures/asr/<dialect>/*.jsonl`, see `tests/asr_contract.rs`).
//!
//! ```text
//! DEEPGRAM_API_KEY=… cargo run -p orchest-provider-stream --features record-fixtures \
//!     --example record_asr_fixture -- --dialect deepgram --audio standard.wav \
//!     --finalize-at-ms 1300 --out candidate.jsonl
//! ```
//!
//! The audio is 16 kHz mono PCM s16le, raw or in a WAV file, streamed in
//! `--chunk-ms` chunks at real-time pace. `--finalize-at-ms` sends
//! `SessionInput::Finalize` once that much audio has been sent. The key comes
//! from `--key-env` (default per dialect below); `--api-url` and repeated
//! `--option key=value` fill the rest of the `ProviderConfig`. The fixture
//! keeps input sizes and frame kinds, never audio or uplink payloads, and
//! redacts downlink identifiers.
//!
//! Only the pinned synthetic sample is accepted. Generate it with
//! scripts/make-asr-audio.sh. Downlink transcripts are stored as-is.

use std::time::Duration;

use bytes::Bytes;
use orchest_protocol::{
    Asr, AudioFormat, ErrorCode, LifecycleEvent, SessionInput, StreamEvent,
    StreamingTranscribeRequest,
};
use orchest_provider_core::registry::ProviderConfig;
use orchest_provider_stream::asr::{
    aliyun, deepgram, elevenlabs, soniox, volcengine, FINALIZE_OPERATION,
};
use orchest_provider_stream::fixture::{
    install_recorder, record_input, render_fixture, FixtureInput, FixtureLine,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const SAMPLE_RATE: usize = 16_000;

fn default_key_env(dialect: &str) -> &'static str {
    match dialect {
        "deepgram" => "DEEPGRAM_API_KEY",
        "elevenlabs" => "ELEVENLABS_API_KEY",
        "soniox" => "SONIOX_API_KEY",
        "volcengine" => "VOLCENGINE_ASR_API_KEY",
        _ => "DASHSCOPE_API_KEY",
    }
}

struct Args {
    dialect: String,
    model: String,
    audio: String,
    out: String,
    key_env: Option<String>,
    api_url: Option<String>,
    request: serde_json::Map<String, Value>,
    options: serde_json::Map<String, Value>,
    finalize_at_ms: Option<u64>,
    chunk_ms: u64,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        dialect: String::new(),
        model: String::new(),
        audio: String::new(),
        out: String::new(),
        key_env: None,
        api_url: None,
        request: serde_json::Map::new(),
        options: serde_json::Map::new(),
        finalize_at_ms: None,
        chunk_ms: 100,
    };
    let mut iter = std::env::args().skip(1);
    while let Some(flag) = iter.next() {
        let mut value = || iter.next().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--dialect" => args.dialect = value()?,
            "--model" => args.model = value()?,
            "--audio" => args.audio = value()?,
            "--out" => args.out = value()?,
            "--key-env" => args.key_env = Some(value()?),
            "--api-url" => args.api_url = Some(value()?),
            "--option" | "--request-option" => {
                let pair = value()?;
                let (key, raw) = pair.split_once('=').ok_or("--option takes key=value")?;
                if key == "access_key" {
                    return Err("use --access-key-env instead of a command-line secret".into());
                }
                let parsed = serde_json::from_str(raw).unwrap_or_else(|_| json!(raw));
                let opts = if flag == "--option" {
                    &mut args.options
                } else {
                    &mut args.request
                };
                opts.insert(key.into(), parsed);
            }
            "--access-key-env" => {
                let secret = std::env::var(value()?).map_err(|_| "missing access key")?;
                args.options
                    .insert("access_key".into(), Value::String(secret));
            }
            "--finalize-at-ms" => {
                args.finalize_at_ms = Some(value()?.parse().map_err(|e| format!("{e}"))?)
            }
            "--chunk-ms" => args.chunk_ms = value()?.parse().map_err(|e| format!("{e}"))?,
            other => return Err(format!("unknown flag {other}")),
        }
    }
    if args.dialect.is_empty() || args.audio.is_empty() || args.out.is_empty() {
        return Err("--dialect, --audio and --out are required".into());
    }
    Ok(args)
}

fn pcm_bytes(data: &[u8]) -> Result<&[u8], String> {
    if !data.starts_with(b"RIFF") {
        return Ok(data);
    }
    if data.get(8..12) != Some(b"WAVE") {
        return Err("expected a WAVE file".into());
    }
    let mut offset = 12;
    let mut valid_format = false;
    while offset + 8 <= data.len() {
        let size = u32::from_le_bytes(data[offset + 4..offset + 8].try_into().unwrap()) as usize;
        let start = offset + 8;
        let chunk = data.get(start..start + size).ok_or("truncated WAV chunk")?;
        match &data[offset..offset + 4] {
            b"fmt " => {
                // PCM, mono, 16 kHz, 32 kB/s, two bytes per sample, 16 bits.
                valid_format =
                    chunk.starts_with(&[1, 0, 1, 0, 128, 62, 0, 0, 0, 125, 0, 0, 2, 0, 16, 0]);
            }
            b"data" if valid_format => return Ok(chunk),
            b"data" => return Err("expected mono PCM16LE at 16 kHz".into()),
            _ => {}
        }
        offset = start + size + (size & 1);
    }
    Err("missing WAV data".into())
}

fn build_asr(args: &Args, config: &ProviderConfig) -> Result<Box<dyn Asr>, String> {
    let built: Result<Box<dyn Asr>, _> = match args.dialect.as_str() {
        "aliyun" => aliyun::from_provider_config(config).map(|a| Box::new(a) as Box<dyn Asr>),
        "deepgram" => deepgram::from_provider_config(config).map(|a| Box::new(a) as Box<dyn Asr>),
        "elevenlabs" => {
            elevenlabs::from_provider_config(config).map(|a| Box::new(a) as Box<dyn Asr>)
        }
        "soniox" => soniox::from_provider_config(config).map(|a| Box::new(a) as Box<dyn Asr>),
        "volcengine" => {
            volcengine::from_provider_config(config).map(|a| Box::new(a) as Box<dyn Asr>)
        }
        other => return Err(format!("unknown dialect {other}")),
    };
    built.map_err(|e| e.message)
}

#[tokio::main]
async fn main() -> Result<(), String> {
    tokio::time::timeout(Duration::from_secs(45), record())
        .await
        .map_err(|_| "recording timed out")?
}

async fn record() -> Result<(), String> {
    let args = parse_args()?;
    let key_env = args
        .key_env
        .clone()
        .unwrap_or_else(|| default_key_env(&args.dialect).into());
    let api_key = std::env::var(&key_env).map_err(|_| format!("{key_env} is not set"))?;
    let mut config = ProviderConfig::new(args.dialect.clone(), args.model.clone());
    config.api_key = Some(api_key.clone());
    config.api_url = args.api_url.clone();
    config.options = Value::Object(args.options.clone());
    let asr = build_asr(&args, &config)?;
    let audio = tokio::fs::read(&args.audio)
        .await
        .map_err(|e| e.to_string())?;
    let pcm = pcm_bytes(&audio)?;
    let finalize_at = args.finalize_at_ms.ok_or("missing --finalize-at-ms")?;
    if !(1..=1000).contains(&args.chunk_ms)
        || finalize_at == 0
        || finalize_at % args.chunk_ms != 0
        || pcm.len() % 2 != 0
        || finalize_at >= (pcm.len() / 32) as u64
    {
        return Err("expected aligned chunks and audio before and after Finalize".into());
    }
    let digest = hex::encode(Sha256::digest(pcm));
    if digest != include_str!("../tests/fixtures/asr/standard.sha256").trim() {
        return Err("unexpected PCM digest, use scripts/make-asr-audio.sh".into());
    }
    let pcm = pcm.to_vec();

    let log = install_recorder();
    let mut handle = asr
        .start_stream(StreamingTranscribeRequest {
            format: AudioFormat::Pcm16Le,
            language: None,
            options: Value::Object(args.request.clone()),
        })
        .await
        .map_err(|e| e.message)?;
    let chunk = SAMPLE_RATE * 2 * args.chunk_ms as usize / 1000;
    let input = handle.input.clone();

    let chunk_ms = args.chunk_ms;
    let sender = tokio::spawn(async move {
        let mut sent_ms = 0;
        let mut finalized = false;
        for piece in pcm.chunks(chunk) {
            record_input(FixtureInput::Audio { bytes: piece.len() });
            if input
                .send(SessionInput::Audio(Bytes::copy_from_slice(piece)))
                .await
                .is_err()
            {
                return Err("session stopped accepting audio");
            }
            sent_ms += chunk_ms;
            if !finalized && sent_ms >= finalize_at {
                finalized = true;
                record_input(FixtureInput::Finalize);
                input
                    .send(SessionInput::Finalize)
                    .await
                    .map_err(|_| "Finalize not sent")?;
            }
            tokio::time::sleep(Duration::from_millis(chunk_ms)).await;
        }
        record_input(FixtureInput::End);
        Ok(())
    });
    drop(handle.input);
    let mut closed = false;
    while let Some(event) = handle.events.next().await {
        match event {
            StreamEvent::Error { error, fatal }
                if fatal
                    || error.code != ErrorCode::UnsupportedOption
                    || error.diagnostic_metadata["operation"] != FINALIZE_OPERATION =>
            {
                return Err(format!("ASR failed ({:?})", error.code))
            }
            StreamEvent::Lifecycle(LifecycleEvent::SessionClosed) => closed = true,
            _ => {}
        }
    }
    sender.await.map_err(|_| "audio task failed")??;
    if !closed {
        return Err("missing SessionClosed".into());
    }

    let mut lines = vec![FixtureLine::Meta(json!({
        "dialect": args.dialect,
        "model": asr.model_name(),
        "source": "recorded",
        "pcm_sha256": digest,
        "finalize_at_ms": args.finalize_at_ms,
    }))];
    lines.extend(log.lock().expect("recorder lock").drain(..));
    let rendered = render_fixture(&lines);
    if rendered.contains(&api_key)
        || args
            .options
            .get("access_key")
            .and_then(Value::as_str)
            .is_some_and(|key| rendered.contains(key))
        || lines
            .iter()
            .skip(1)
            .any(|l| matches!(l, FixtureLine::Meta(_)))
    {
        return Err("unsafe or incomplete recording".into());
    }
    tokio::fs::write(&args.out, rendered)
        .await
        .map_err(|e| format!("{}: {e}", args.out))?;
    eprintln!("wrote {} lines to {}", lines.len(), args.out);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wav_checks_format_and_chunk_length() {
        let mut wav = b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80>\0\0\0}\0\0\x02\0\x10\0data\x04\0\0\0abcd".to_vec();
        assert_eq!(pcm_bytes(&wav).unwrap(), b"abcd");
        for offset in [20, 22, 24, 34] {
            wav[offset] ^= 1;
            assert!(pcm_bytes(&wav).is_err());
            wav[offset] ^= 1;
        }
        wav.pop();
        assert!(pcm_bytes(&wav).is_err());
        assert!(pcm_bytes(b"RIFF").is_err());
    }
}
