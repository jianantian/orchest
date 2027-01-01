//! MiniMax reuses one task but restarts native timestamps on each sentence.
use super::*;
use crate::tts::minimax::{decode_hex_audio, from_provider_config, InboundFrame};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Packet {
    event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_final: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sample_rate: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    words: Option<Vec<Value>>,
}

#[tokio::test]
#[ignore = "paid MiniMax synthesis"]
async fn live_minimax() {
    for model in ["speech-2.8-hd", "speech-2.8-turbo"] {
        record(model).await;
    }
}
async fn record(model: &str) {
    let cfg = ProviderConfig::new("minimax", model)
        .with_api_key(std::env::var("MINIMAX_API_KEY").unwrap());
    let adapter = from_provider_config(&cfg).unwrap();
    INBOUND.set(Some(Vec::new()));
    let audio = timeout(Duration::from_secs(45), async {
        let handle = adapter
            .start_duplex_stream(TtsDuplexRequest {
                voice: "male-qn-qingse".into(),
                format: AudioFormat::Pcm16Le,
                options: json!({"require_capabilities":["words"]}),
            })
            .await
            .unwrap();
        exercise(handle, Some(model), Some(32000)).await
    })
    .await
    .unwrap();
    let mut packets = Vec::new();
    let mut received = Vec::new();
    let mut index = 0;
    for frame in INBOUND.take().unwrap() {
        let v: InboundFrame = serde_json::from_str(frame.as_text().unwrap()).unwrap();
        assert_eq!(v.base_resp.status_code, 0);
        let data = decode_hex_audio(v.data.as_ref().and_then(|d| d.audio.as_deref())).unwrap();
        received.extend_from_slice(&data);
        if matches!(
            v.event.as_str(),
            "task_flushed" | "task_canceled" | "task_finished"
        ) {
            let pcm = &audio[index];
            assert_eq!(pcm.len() % 2, 0);
            let peak = pcm
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
                .max()
                .unwrap();
            eprintln!(
                "minimax context {} bytes {} peak {peak}",
                index + 1,
                pcm.len()
            );
            assert!(peak > 0);
            if index == 1 {
                assert!(received.starts_with(pcm));
            } else {
                assert!(received == *pcm);
            }
            index += 1;
            received.clear();
        }
        let continued = v.event == "task_continued";
        packets.push(Packet {
            words: v
                .data
                .as_ref()
                .and_then(|data| data.subtitle.as_ref())
                .map(|s| words(&s["timestamped_words"], &["word", "time_begin", "time_end"])),
            event: v.event,
            bytes: continued.then_some(data.len()),
            is_final: continued.then_some(v.is_final),
            sample_rate: v.extra_info.and_then(|v| v["audio_sample_rate"].as_u64()),
        });
    }
    assert_eq!(index, 3);
    assert!(received.is_empty());
    verify(&packets).await;
    if let Some(dir) = std::env::var_os("ORCHEST_TTS_CAPTURE_DIR") {
        let path = std::path::PathBuf::from(dir).join(format!("minimax-{model}.jsonl"));
        let mut file = std::fs::File::create_new(path).unwrap();
        for packet in packets {
            use std::io::Write;
            writeln!(file, "{}", serde_json::to_string(&packet).unwrap()).unwrap();
        }
    }
}

#[tokio::test]
async fn replay_minimax() {
    let frames = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/tts/minimax.jsonl"
    ))
    .lines()
    .map(|s| serde_json::from_str(s).unwrap())
    .collect::<Vec<_>>();
    verify(&frames).await;
}

async fn verify(frames: &[Packet]) {
    let (mut server, transport) = Fixture::new(Dialect::Minimax);
    let aligned = frames.iter().any(|p| p.words.is_some());
    let client = async {
        let h = open_fixture_options(Dialect::Minimax, transport, AudioFormat::Pcm16Le, aligned)
            .await
            .unwrap();
        exercise(h, None, aligned.then_some(32000)).await
    };
    let serve = async {
        let mut context = 0;
        let mut totals = [0; 3];
        let mut finals = [0; 3];
        for packet in frames {
            let evt = packet.event.as_str();
            let mut reply = json!({"event":evt,"base_resp":{"status_code":0}});
            if evt == "task_started" {
                server.assert_command("", "task_start", 0).await;
            }
            let first = evt == "task_continued" && totals[context] == 0;
            if let Some(n) = packet.bytes {
                assert_eq!(evt, "task_continued");
                assert_eq!(n % 2, 0);
                totals[context] += n;
                reply["data"] = json!({"audio":hex::encode(vec![context as u8+1;n])});
                if let Some(words) = &packet.words {
                    reply["data"]["subtitle"] = json!({"timestamped_words":words});
                }
                reply["is_final"] = json!(packet.is_final.unwrap());
                if packet.is_final == Some(true) {
                    assert_eq!(packet.sample_rate, Some(32000));
                    finals[context] += 1;
                    reply["extra_info"] = json!({"audio_sample_rate":packet.sample_rate});
                }
            }
            server.send(WsFrame::Text(reply.to_string())).await;
            match evt {
                "task_started" => server.assert_text(FIRST).await,
                "task_continued" if first && context == 0 => {
                    server.assert_text(MORE).await;
                    server.assert_command("", "task_flush", 0).await;
                }
                "task_flushed" => {
                    context = 1;
                    server.assert_text(CANCEL).await;
                }
                "task_continued" if first && context == 1 => {
                    server.assert_command("", "task_cancel", 0).await;
                }
                "task_canceled" => {
                    context = 2;
                    server.assert_text(LAST).await;
                    server.assert_command("", "task_finish", 0).await;
                }
                _ => {}
            }
        }
        assert!(server.sent.recv().await.is_none());
        assert_eq!(finals[0], 2);
        assert_eq!(finals[2], 1);
        totals
    };
    let (audio, totals) = timeout(Duration::from_secs(5), async {
        tokio::join!(client, serve)
    })
    .await
    .unwrap();
    for (i, pcm) in audio.iter().enumerate() {
        assert!(pcm.iter().all(|b| usize::from(*b) == i + 1));
        if i == 1 {
            assert!(pcm.len() <= totals[i]);
        } else {
            assert_eq!(pcm.len(), totals[i]);
        }
    }
}

#[tokio::test]
async fn replay_minimax_words() {
    for recording in [
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/tts/minimax-speech-2.8-hd.jsonl"
        )),
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/tts/minimax-speech-2.8-turbo.jsonl"
        )),
    ] {
        let frames: Vec<Packet> = recording
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert!(frames.iter().any(|p| p.words.is_some()));
        verify(&frames).await;
    }
}
