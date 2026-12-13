#![cfg(any(feature = "http", feature = "stream"))]

use orchest_protocol::{AudioFormat, VoiceOutcome};
use orchest_provider::ProviderConfig;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

struct Fixture(Child);

impl Fixture {
    fn start(provider: &str, operation: &str, expected_model: &str) -> (Self, Value) {
        let mut fixture = Self(
            Command::new("python3")
                .args([
                    "-I",
                    concat!(
                        env!("CARGO_MANIFEST_DIR"),
                        "/tests/fixtures/voice_routes.py"
                    ),
                    provider,
                    operation,
                    expected_model,
                ])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut line = String::new();
        BufReader::new(fixture.0.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        (fixture, serde_json::from_str(&line).unwrap())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(feature = "http")]
#[tokio::test]
async fn batch_asr_routes_and_meters_the_effective_model() {
    use orchest_protocol::TranscribeRequest;

    for (provider, model, field, transcript, duration_ms) in [
        ("assemblyai", "Team/A:Next", "speech_model", "first", 1250),
        (
            "speechmatics",
            "Team/S:Next",
            "operating_point",
            "second",
            2500,
        ),
    ] {
        for (options, expected) in [
            (json!({}), model),
            (json!({(field): "Override/Team:V2"}), "Override/Team:V2"),
        ] {
            let (mut fixture, endpoint) = Fixture::start(provider, "batch", expected);
            let cfg = ProviderConfig::new(provider, model)
                .with_api_key("fixture-key")
                .with_api_url(format!("{}/{provider}", endpoint["url"].as_str().unwrap()));
            let adapter = orchest_provider::asr::build(&cfg, Some("batch")).unwrap();
            let result = adapter
                .transcribe(TranscribeRequest {
                    audio: b"sample".to_vec().into(),
                    format: AudioFormat::Mp3,
                    language: None,
                    options,
                })
                .await
                .unwrap();
            assert!(fixture.0.wait().unwrap().success());
            assert_eq!(result.text, transcript);
            let usage = result.voice_usage.unwrap();
            assert_eq!(usage.provider, provider);
            assert_eq!(usage.model, expected);
            assert_eq!(usage.outcome, VoiceOutcome::Completed);
            assert_eq!(usage.audio_duration_ms.unwrap().value, duration_ms);
            assert_eq!(usage.cost_estimate, None);
        }
    }
}

#[cfg(feature = "stream")]
#[tokio::test]
async fn tts_stream_and_duplex_route_audio_and_usage() {
    use orchest_protocol::{
        LifecycleEvent, StreamEvent, SynthesizeRequest, TtsDuplexRequest, TtsEvent, TtsInput,
    };

    for (provider, operation, model, audio, billed) in [
        (
            "aliyun",
            "stream",
            "Team/A:Next",
            b"aliyun-audio".as_slice(),
            7,
        ),
        ("aliyun", "duplex", "Team/A:V2", b"aliyun-audio", 7),
        ("minimax", "stream", "Team/M:Next", b"\x00a\xff", 8),
        ("minimax", "duplex", "Team/M:V2", b"\x00a\xff", 8),
    ] {
        let (mut fixture, endpoint) = Fixture::start(provider, operation, model);
        let mut cfg = ProviderConfig::new(provider, model)
            .with_api_key("fixture-key")
            .with_api_url(format!(
                "{}/{provider}/{operation}",
                endpoint["url"].as_str().unwrap()
            ));
        cfg.options = json!({"ca_cert_pem": endpoint["ca"]});
        let adapter = orchest_provider::tts::build(&cfg).unwrap();
        let (mut events, input) = if operation == "duplex" {
            let session = adapter
                .start_duplex_stream(TtsDuplexRequest {
                    voice: "speaker".into(),
                    format: AudioFormat::Mp3,
                    options: json!({}),
                })
                .await
                .unwrap();
            session
                .input
                .send(TtsInput::Append("hello".into()))
                .await
                .unwrap();
            (session.events, Some(session.input))
        } else {
            let events = adapter
                .stream_synthesize(SynthesizeRequest {
                    text: "hello".into(),
                    voice: Some("speaker".into()),
                    format: AudioFormat::Mp3,
                    options: json!({}),
                })
                .await
                .unwrap();
            (events, None)
        };
        match events.next().await {
            Some(StreamEvent::AudioDelta {
                data, format, tts, ..
            }) => {
                assert_eq!(data.as_ref(), audio);
                assert_eq!(format, AudioFormat::Mp3);
                assert_eq!(tts.is_some(), input.is_some());
            }
            other => panic!("{provider}/{operation} expected audio, got {other:?}"),
        }
        if let Some(input) = input {
            input.send(TtsInput::Close).await.unwrap();
            assert!(matches!(
                events.next().await,
                Some(StreamEvent::Tts(TtsEvent::ContextEnded { .. }))
            ));
            assert!(matches!(
                events.next().await,
                Some(StreamEvent::Lifecycle(LifecycleEvent::SessionClosed))
            ));
        } else {
            assert!(matches!(
                events.next().await,
                Some(StreamEvent::Done { .. })
            ));
        }
        assert!(events.next().await.is_none());
        let usage = events.take_voice_usage().await.unwrap();
        assert_eq!(usage.provider, provider);
        assert_eq!(usage.model, model);
        assert_eq!(usage.outcome, VoiceOutcome::Completed);
        assert_eq!(usage.input_characters, Some(5));
        assert_eq!(usage.billed_characters, Some(billed));
        assert_eq!(usage.cost_estimate, None);
        assert!(fixture.0.wait().unwrap().success());
    }
}
