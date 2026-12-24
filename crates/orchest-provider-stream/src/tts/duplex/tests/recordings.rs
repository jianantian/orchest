//! Explicit, paid captures and offline replay of the same duplex journey.
use super::*;
use crate::tts::{aliyun, volcengine};
use orchest_protocol::{Tts, TtsDuplexRequest};
use orchest_provider_core::registry::ProviderConfig;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::time::Instant;

mod minimax;
mod replay;
mod timing;

const FIRST: &str = "春天来了，花儿开了。";
const MORE: &str = "小鸟在唱歌。";
const CANCEL: &str = "这段话会被取消，请不要继续朗读。";
const LAST: &str = "再见，明天见。";

// Only the opt-in current-thread tests install a sink. No credentials,
// uplink, vendor IDs or audio are serialized.
thread_local! {
    static INBOUND: RefCell<Option<Vec<WsFrame>>> = const {RefCell::new(None)};
}
pub(in crate::tts::duplex) fn capture(frame: &WsFrame) {
    INBOUND.with_borrow_mut(|sink| {
        if let Some(frames) = sink {
            frames.push(frame.clone());
        }
    });
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "snake_case")]
enum Frame {
    Aliyun(Value),
    Volcengine(i32, Value),
    Pcm(usize),
}

impl Frame {
    fn starts_context(&self) -> bool {
        match self {
            Self::Aliyun(v) => v["header"]["event"] == "task-started",
            Self::Volcengine(150, _) => true,
            _ => false,
        }
    }

    fn ends_context(&self) -> bool {
        match self {
            Self::Aliyun(v) => v["header"]["event"] == "task-finished",
            Self::Volcengine(151 | 152, _) => true,
            _ => false,
        }
    }
}

// Keep only the documented timing fields even if a service starts adding
// account or request metadata inside individual word objects.
fn words(value: &Value, allowed: &[&str]) -> Vec<Value> {
    let mut words = value.as_array().unwrap().clone();
    for word in &mut words {
        word.as_object_mut()
            .unwrap()
            .retain(|key, _| allowed.contains(&key.as_str()));
    }
    words
}

fn sanitize(dialect: Dialect, raw: Vec<WsFrame>, audio: &[Vec<u8>; 3]) -> Vec<Frame> {
    let mut active = String::new();
    let mut received = Vec::new();
    let mut frames = Vec::new();
    let mut index = 0;
    for frame in raw {
        match (dialect, frame) {
            (Dialect::Aliyun, WsFrame::Text(text)) => {
                let v: Value = serde_json::from_str(&text).unwrap();
                let event = v["header"]["event"].as_str().unwrap();
                let task = v["header"]["task_id"].as_str().unwrap();
                if event == "task-started" {
                    assert!(task != active, "reused task ID");
                    active = task.into();
                }
                assert!(!task.is_empty() && task == active, "wrong TTS task");
                let mut safe = json!({"header":{"event":event},"payload":{}});
                let output = &v["payload"]["output"];
                if output["type"] == "sentence-end" {
                    let sentence = &output["sentence"];
                    let timestamps = words(&sentence["words"], &["text", "begin_time", "end_time"]);
                    safe["payload"]["output"] = json!({
                        "type":"sentence-end",
                        "sentence":{"index":sentence["index"].as_u64().unwrap(),"words":timestamps}
                    });
                } else if event == "result-generated" {
                    // Intermediate snapshots repeat words. Only final timestamps count.
                    safe["payload"]["output"] = json!({"type":output["type"]});
                }
                if let Some(n) = v
                    .pointer("/payload/usage/characters")
                    .and_then(Value::as_u64)
                {
                    safe["payload"]["usage"] = json!({"characters":n});
                }
                frames.push(Frame::Aliyun(safe));
            }
            (Dialect::Aliyun, WsFrame::Binary(data)) => {
                frames.push(Frame::Pcm(data.len()));
                received.extend(data);
            }
            (Dialect::Volcengine, WsFrame::Binary(data)) => {
                match volcengine::parse_frame(&data).unwrap() {
                    volcengine::VolcengineFrame::Audio {
                        event,
                        session_id,
                        data,
                    } => {
                        assert_eq!(event, 352);
                        assert!(
                            !session_id.is_empty() && session_id == active,
                            "wrong TTS session"
                        );
                        frames.push(Frame::Pcm(data.len()));
                        received.extend(data);
                    }
                    volcengine::VolcengineFrame::Meta {
                        event,
                        session_id,
                        payload,
                    } => {
                        if event == 150 {
                            assert!(session_id != active, "reused session ID");
                            active = session_id.clone();
                        }
                        if event >= 100 {
                            assert!(
                                !session_id.is_empty() && session_id == active,
                                "wrong TTS session"
                            );
                        }
                        let safe = match event {
                            364 => {
                                let timestamps =
                                    words(&payload["words"], &["word", "startTime", "endTime"]);
                                json!({"text":payload["text"],"words":timestamps})
                            }
                            152 => {
                                json!({"usage":{"text_words":payload["usage"]["text_words"].as_u64()}})
                            }
                            _ => json!({}),
                        };
                        frames.push(Frame::Volcengine(event, safe));
                    }
                    _ => panic!("unexpected error frame"),
                }
            }
            _ => panic!("unexpected protocol"),
        }
        if frames.last().is_some_and(Frame::ends_context) {
            if index == 1 {
                assert!(received.starts_with(&audio[index]));
            } else {
                assert!(
                    received == audio[index],
                    "delivered audio differs from provider"
                );
            }
            received.clear();
            index += 1;
        }
    }
    assert_eq!(index, 3);
    assert!(received.is_empty());
    frames
}

#[tokio::test]
#[ignore = "paid DashScope synthesis"]
async fn live_aliyun() {
    run(
        Dialect::Aliyun,
        "aliyun",
        "DASHSCOPE_API_KEY",
        "longxiaochun_v2",
        json!({"require_capabilities":["words"]}),
    )
    .await;
}

#[tokio::test]
#[ignore = "paid Volcengine synthesis"]
async fn live_volcengine() {
    run(
        Dialect::Volcengine,
        "volcengine",
        "VOLCENGINE_API_KEY",
        "zh_female_vv_uranus_bigtts",
        json!({"require_capabilities":["words"]}),
    )
    .await;
}

async fn run(dialect: Dialect, name: &str, key: &str, voice: &str, options: Value) {
    let mut cfg = ProviderConfig::new(name, "");
    cfg.api_key = Some(std::env::var(key).unwrap());
    let adapter: Box<dyn Tts> = match dialect {
        Dialect::Aliyun => Box::new(aliyun::from_provider_config(&cfg).unwrap()),
        Dialect::Volcengine => Box::new(volcengine::from_provider_config(&cfg).unwrap()),
        _ => unreachable!(),
    };
    INBOUND.set(Some(Vec::new()));
    let audio = timeout(Duration::from_secs(45), async {
        let handle = adapter
            .start_duplex_stream(TtsDuplexRequest {
                voice: voice.into(),
                format: AudioFormat::Pcm16Le,
                options,
            })
            .await
            .unwrap();
        exercise(handle, Some(name), Some(24000)).await
    })
    .await
    .expect("duplex timed out");
    let frames = sanitize(dialect, INBOUND.take().unwrap(), &audio);
    for (i, pcm) in audio.iter().enumerate() {
        assert_eq!(pcm.len() % 2, 0);
        let peak = pcm
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
            .max()
            .unwrap();
        eprintln!("{name} context {} bytes {} peak {peak}", i + 1, pcm.len());
        if i != 1 {
            assert!(peak > 0);
        }
    }
    timing::check(&frames);
    replay::verify(dialect, &frames).await;
    if let Some(dir) = std::env::var_os("ORCHEST_TTS_CAPTURE_DIR") {
        let dir = std::path::PathBuf::from(dir);
        let data = frames
            .iter()
            .map(|frame| serde_json::to_string(frame).unwrap() + "\n")
            .collect::<String>();
        assert!(!data.contains(cfg.api_key.as_ref().unwrap()));
        let path = dir.join(format!("{name}.jsonl"));
        let mut file = std::fs::File::create_new(path).unwrap();
        std::io::Write::write_all(&mut file, data.as_bytes()).unwrap();
    }
}

async fn exercise(mut h: TtsDuplexHandle, live: Option<&str>, rate: Option<u64>) -> [Vec<u8>; 3] {
    let mut timed_text = [String::new(), String::new(), String::new()];
    let mut starts = Vec::new();
    let mut ends = [0.0_f64; 3];
    let mut id = 1;
    let mut accepted = false;
    let mut ended = false;
    let mut seq = 0;
    let mut audio: [Vec<u8>; 3] = Default::default();
    let start = Instant::now();
    h.input.send(TtsInput::Append(FIRST.into())).await.unwrap();
    while let Some(e) = h.events.next().await {
        match e {
            StreamEvent::AudioDelta {
                data,
                tts: Some(ctx),
                sequence,
                format,
            } => {
                assert!(!ended && !data.is_empty());
                assert_eq!(format, AudioFormat::Pcm16Le);
                seq += 1;
                assert_eq!(sequence, seq);
                assert_eq!(ctx.context_id, id);
                assert_eq!(ctx.flush_id, accepted.then_some(1));
                let buffer = &mut audio[id as usize - 1];
                starts.push((id, buffer.len()));
                if buffer.is_empty() {
                    if id == 1 {
                        if let Some(name) = live {
                            eprintln!("{name} first audio after {:?}", start.elapsed());
                        }
                        h.input.send(TtsInput::Append(MORE.into())).await.unwrap();
                        h.input.send(TtsInput::Flush).await.unwrap();
                    } else if id == 2 {
                        h.input.send(TtsInput::Cancel).await.unwrap();
                    }
                }
                buffer.extend_from_slice(&data);
            }
            StreamEvent::TtsWords {
                context_id,
                flush_id,
                audio_start_sequence,
                words,
            } => {
                assert_eq!(context_id, id);
                assert_eq!(flush_id, accepted.then_some(1));
                let idx = id as usize - 1;
                let (owner, offset) = starts[(audio_start_sequence - 1) as usize];
                assert_eq!(owner, id);
                let base_ms = offset as f64 * 500.0 / rate.unwrap() as f64;
                for word in words {
                    assert!(word.start_ms + base_ms >= ends[idx]);
                    ends[idx] = word.end_ms + base_ms;
                    timed_text[idx].push_str(&word.text);
                }
            }
            StreamEvent::Tts(TtsEvent::FlushAccepted {
                context_id: 1,
                flush_id: 1,
            }) if id == 1 && !accepted => accepted = true,
            StreamEvent::Tts(TtsEvent::Flushed {
                context_id: 1,
                flush_id: 1,
            }) if id == 1 && accepted => {
                id = 2;
                accepted = false;
                h.input.send(TtsInput::Append(CANCEL.into())).await.unwrap();
            }
            StreamEvent::Tts(TtsEvent::Cancelled { context_id: 2 }) if id == 2 => {
                id = 3;
                h.input.send(TtsInput::Append(LAST.into())).await.unwrap();
                h.input.send(TtsInput::Close).await.unwrap();
            }
            StreamEvent::Tts(TtsEvent::ContextEnded { context_id: 3 }) if id == 3 && !ended => {
                ended = true
            }
            StreamEvent::Lifecycle(LifecycleEvent::SessionClosed) if ended => {
                assert!(h.events.next().await.is_none());
                assert!(audio.iter().all(|pcm| !pcm.is_empty()));
                if let Some(rate) = rate {
                    assert_eq!(timed_text[0], format!("{FIRST}{MORE}"));
                    assert_eq!(timed_text[2], LAST);
                    for i in [0, 2] {
                        assert!(
                            ends[i] > 0.0 && ends[i] <= audio[i].len() as f64 * 500.0 / rate as f64
                        );
                    }
                }
                return audio;
            }
            other => panic!("unexpected event {other:?}"),
        }
    }
    panic!("no close")
}
