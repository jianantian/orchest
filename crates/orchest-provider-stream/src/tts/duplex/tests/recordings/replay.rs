use super::*;

#[tokio::test]
async fn replay_aliyun() {
    replay(
        Dialect::Aliyun,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/tts/aliyun.jsonl"
        )),
    )
    .await;
}

#[tokio::test]
async fn replay_volcengine() {
    replay(
        Dialect::Volcengine,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/tts/volcengine.jsonl"
        )),
    )
    .await;
}

async fn replay(dialect: Dialect, text: &str) {
    let frames: Vec<Frame> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    timing::check(&frames);
    verify(dialect, &frames).await;
}

pub(super) async fn verify(dialect: Dialect, frames: &[Frame]) {
    let (fixture, transport) = Fixture::new(dialect);
    let client = async {
        let handle = open_fixture_options(dialect, transport, AudioFormat::Pcm16Le, true)
            .await
            .unwrap();
        exercise(handle, None, Some(24000)).await
    };
    let (audio, expected) = timeout(Duration::from_secs(3), async {
        tokio::join!(client, serve(fixture, frames))
    })
    .await
    .expect("replay stalled");
    for (i, pcm) in audio.iter().enumerate() {
        assert!(
            pcm.iter().all(|&byte| usize::from(byte) == i + 1),
            "leaked audio"
        );
        if i != 1 {
            assert_eq!(pcm.len(), expected[i]);
        }
    }
}

// Rebind task/session IDs and use a different PCM marker per context. Delay
// each boundary response until the driver actually sends its command.
async fn serve(mut server: Fixture, frames: &[Frame]) -> [usize; 3] {
    let mut id = 0;
    let mut bytes = [0; 3];
    for frame in frames.iter().cloned() {
        let start = frame.starts_context();
        if start {
            id += 1;
            server.assert_command("run-task", "", 100).await;
        }
        let reply = match frame {
            Frame::Aliyun(mut value) => {
                assert_eq!(server.dialect, Dialect::Aliyun);
                value["header"]["task_id"] = json!(server.id);
                WsFrame::Text(value.to_string())
            }
            Frame::Volcengine(event, payload) => {
                assert_eq!(server.dialect, Dialect::Volcengine);
                if event == 50 {
                    server.assert_command("", "", 1).await;
                }
                if event == 52 {
                    server.assert_command("", "", 2).await;
                }
                server_frame(
                    event,
                    &server.id,
                    &serde_json::to_vec(&payload).unwrap(),
                    false,
                )
            }
            Frame::Pcm(len) => {
                let pcm = vec![id as u8; len];
                let first = bytes[id - 1] == 0;
                bytes[id - 1] += len;
                let reply = if server.dialect == Dialect::Aliyun {
                    WsFrame::Binary(pcm)
                } else {
                    server_frame(352, &server.id, &pcm, true)
                };
                server.send(reply).await;
                if first && id == 1 {
                    server.assert_text(MORE).await;
                    server.assert_command("finish-task", "", 102).await;
                } else if first && id == 2 {
                    let cancel = server.assert_command("finish-task", "", 101).await.unwrap();
                    if server.dialect == Dialect::Aliyun {
                        assert_eq!(cancel["payload"]["input"]["directive"], "cancel");
                    }
                }
                continue;
            }
        };
        server.send(reply).await;
        if start {
            server.assert_text([FIRST, CANCEL, LAST][id - 1]).await;
            if id == 3 {
                server.assert_command("finish-task", "", 102).await;
            }
        }
    }
    assert!(server.sent.recv().await.is_none());
    bytes
}
