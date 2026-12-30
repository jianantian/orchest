use super::*;
fn req(options: Value) -> StreamingTranscribeRequest {
    StreamingTranscribeRequest {
        format: AudioFormat::Pcm16Le,
        language: None,
        options,
    }
}

use crate::asr::assert_finalize_error;
use std::time::Duration;

struct Socket {
    inbound: mpsc::Receiver<Value>,
    outbound: mpsc::Sender<Value>,
}

#[async_trait]
impl ByteDuplex for Socket {
    async fn send(&mut self, frame: WsFrame) -> Result<(), ProtocolError> {
        let event = serde_json::from_str(frame.as_text().unwrap()).unwrap();
        self.outbound
            .send(event)
            .await
            .map_err(|_| failed("write failed"))
    }
    async fn recv(&mut self) -> Option<WsFrame> {
        self.inbound
            .recv()
            .await
            .map(|v| WsFrame::Text(v.to_string()))
    }
}

struct Peer {
    tx: mpsc::Sender<Value>,
    rx: mpsc::Receiver<Value>,
    ids: HashSet<String>,
}
impl Peer {
    fn pair() -> (Socket, Self) {
        let (tx, inbound) = mpsc::channel(16);
        let (outbound, rx) = mpsc::channel(16);
        (
            Socket { inbound, outbound },
            Self {
                tx,
                rx,
                ids: HashSet::new(),
            },
        )
    }
    async fn expect(&mut self, kind: &str) -> Value {
        let e = timeout(Duration::from_secs(2), self.rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(e["type"], kind);
        assert!(self.ids.insert(e["event_id"].as_str().unwrap().into()));
        e
    }
    async fn reply(&self, v: Value) {
        self.tx.send(v).await.unwrap()
    }
    async fn open(options: Value) -> (Self, RealtimeHandle) {
        let (socket, mut peer) = Self::pair();
        let task = tokio::spawn(start(
            socket,
            options::prepare(req(options)).unwrap(),
            crate::asr::control::Control::default(),
        ));
        let create = peer.expect("session.create").await;
        assert_eq!(create["session"]["type"], "transcription");
        assert_eq!(
            create["session"]["audio"]["input"]["transcription"]["model"],
            MODEL
        );
        assert!(!task.is_finished());
        peer.reply(json!({"type":"session.created","session":{"id":"s"}}))
            .await;
        let mut handle = task.await.unwrap().unwrap();
        assert!(
            matches!(next(&mut handle.events).await,StreamEvent::Lifecycle(LifecycleEvent::RouteSelected{model,..}) if model==MODEL)
        );
        assert!(
            matches!(next(&mut handle.events).await,StreamEvent::Lifecycle(LifecycleEvent::SessionStarted{session_id:Some(id)}) if id=="s")
        );
        (peer, handle)
    }
}
async fn next(events: &mut EventStream) -> StreamEvent {
    timeout(Duration::from_secs(2), events.next())
        .await
        .unwrap()
        .unwrap()
}
fn done(id: &str) -> Value {
    json!({"type":"conversation.item.input_audio_transcription.completed","item_id":id,"transcript":"hello","usage":{"audio_duration_ms":400}})
}
async fn sentence(events: &mut EventStream, id: &str) {
    assert!(
        matches!(next(events).await,StreamEvent::Transcript{stability:TranscriptStability::Committed,segment:Some(SegmentRef{segment_id:Some(s),update_kind:TranscriptUpdateKind::Snapshot}),..} if s==id)
    );
    assert!(
        matches!(next(events).await,StreamEvent::Lifecycle(LifecycleEvent::EndOfSpeech{segment:Some(s)}) if s.segment_id.as_deref()==Some(id))
    );
}

#[tokio::test]
async fn rejected_commit_can_retry_and_close_drains_tail() {
    let (mut peer, RealtimeHandle { input, mut events }) = Peer::open(Value::Null).await;
    for attempt in 0..2 {
        input
            .send(SessionInput::Audio(vec![0, 1, 2].into()))
            .await
            .unwrap();
        assert_eq!(
            peer.expect("input_audio_buffer.append").await["audio"],
            "AAEC"
        );
        input.send(SessionInput::Finalize).await.unwrap();
        let commit = peer.expect("input_audio_buffer.commit").await;
        if attempt == 0 {
            peer.reply(json!({"type":"error","event_id":"server","error":{"event_id":commit["event_id"],"code":"short","message":"under 300 ms"}})).await;
            let event = next(&mut events).await;
            assert_finalize_error(&event, ErrorCode::ProviderTaskFailed);
            assert!(
                matches!(event,StreamEvent::Error{error,..} if error.upstream.as_ref().unwrap().code.as_deref()==Some("short"))
            );
        }
    }
    peer.reply(json!({"type":"input_audio_buffer.committed","item_id":"a"}))
        .await;
    peer.reply(json!({"type":"conversation.item.done","item":{"id":"a"}}))
        .await;
    peer.reply(json!({"type":"conversation.item.input_audio_transcription.partial","item_id":"a","partial_transcript":"he","usage":{"audio_duration_ms":300}})).await;
    assert!(
        matches!(next(&mut events).await,StreamEvent::Transcript{stability:TranscriptStability::Provisional,text,..} if text=="he")
    );
    let mut completed = done("a");
    completed["words"] = json!([{"text":"hello","start_ms":0,"end_ms":200}]);
    completed["extension"] = json!({"segments":[{"speaker":"1"}]});
    peer.reply(completed).await;
    assert!(
        matches!(next(&mut events).await,StreamEvent::Extension(CapabilityEventExt::Asr(data)) if data["words"][0]["end_ms"]==200 && data["extension"]["segments"][0]["speaker"]=="1")
    );
    sentence(&mut events, "a").await;
    peer.reply(done("a")).await;
    input
        .send(SessionInput::Audio(vec![0, 1].into()))
        .await
        .unwrap();
    drop(input);
    peer.expect("input_audio_buffer.append").await;
    peer.expect("session.close").await;
    peer.reply(done("tail")).await;
    peer.reply(json!({"type":"session.closed"})).await;
    sentence(&mut events, "tail").await;
    assert!(matches!(
        next(&mut events).await,
        StreamEvent::Lifecycle(LifecycleEvent::SessionClosed)
    ));
    assert!(events.next().await.is_none());
    let usage = events.take_voice_usage().await.unwrap();
    assert_eq!(
        usage.audio_duration_ms.unwrap(),
        VoiceQuantity {
            value: 400,
            source: VoiceUsageSource::ProviderReported
        }
    );
}

#[tokio::test]
async fn vad_never_sends_commit_and_eof_is_fatal() {
    let (mut peer, RealtimeHandle { input, mut events }) =
        Peer::open(json!({"require_capabilities":["speech_started"]})).await;
    input.send(SessionInput::Finalize).await.unwrap();
    assert_finalize_error(&next(&mut events).await, ErrorCode::UnsupportedOption);
    for kind in [
        "input_audio_buffer.speech_started",
        "input_audio_buffer.speech_stopped",
    ] {
        peer.reply(json!({"type":kind,"item_id":"a"})).await;
        assert!(
            matches!(next(&mut events).await,StreamEvent::Extension(CapabilityEventExt::Asr(v)) if v["segment_id"]=="a" && v["type"]==kind)
        );
    }
    drop(input);
    peer.expect("session.close").await;
    drop(peer);
    assert!(matches!(
        next(&mut events).await,
        StreamEvent::Error { fatal: true, .. }
    ));
}

#[tokio::test]
async fn failed_session_answers_pending_commit_before_fatal() {
    let (mut peer, mut handle) = Peer::open(Value::Null).await;
    handle.input.send(SessionInput::Finalize).await.unwrap();
    peer.expect("input_audio_buffer.commit").await;
    peer.reply(json!({"type":"session.failed","error":{"message":"failed","code":"failed"}}))
        .await;
    assert_finalize_error(
        &next(&mut handle.events).await,
        ErrorCode::ProviderTaskFailed,
    );
    assert!(matches!(
        next(&mut handle.events).await,
        StreamEvent::Error { fatal: true, .. }
    ));
    assert!(handle.events.next().await.is_none());
}

#[test]
fn validates_modes_and_projects_options() {
    let c=options::prepare(req(json!({"require_capabilities":["words","speaker","server_endpointing"],"keywords":["orchest"],"sample_rate":8000,"delay":"medium","context":[{"role":"user","text":"hello"}],"extension":{"request":{"show_volume":true}}}))).unwrap();
    let input = &c.payload["session"]["audio"]["input"];
    assert_eq!(input["format"], json!({"rate":8000,"type":"pcm"}));
    assert_eq!(input["transcription"]["keywords"][0], "orchest");
    assert_eq!(input["turn_detection"]["type"], "server_vad");
    let r = &c.payload["extension"]["request"];
    assert_eq!(r["enable_speaker_info"], true);
    assert_eq!(r["show_words_timestamps"], true);
    assert_eq!(r["context"][0]["content"][0]["text"], "hello");
    for options in [
        json!({"turn_detection":{"type":"server_vad","silence_duration_ms":99}}),
        json!({"require_capabilities":["server_endpointing","client_finalize"]}),
        json!({"require_capabilities":["speaker"],"delay":"low"}),
        json!({"extension":{"request":{"show_volume":true}}}),
        json!({"require_capabilities":["words"],"extension":{"request":{"show_words_timestamps":false}}}),
        json!({"sample_rate":0}),
        json!({"model_name":"bigmodel"}),
    ] {
        assert!(options::prepare(req(options)).is_err())
    }
}

#[test]
fn late_completion_and_out_of_order_errors_do_not_settle_other_commits() {
    let mut state = State::default();
    for name in ["late", "active", "rejected"] {
        state.pending.push_back(Commit {
            event: name.into(),
            item: None,
            deadline: Some(if name == "late" {
                Instant::now()
            } else {
                Instant::now() + FINALIZE_TIMEOUT
            }),
        });
    }
    let expired = state.expire(None).unwrap();
    assert_eq!(expired.len(), 1);
    assert_finalize_error(&expired[0], ErrorCode::Timeout);
    let rejected = state
        .map(json!({"type":"error","error":{"event_id":"rejected"}}))
        .unwrap();
    assert_finalize_error(&rejected[0], ErrorCode::ProviderTaskFailed);
    for id in ["a", "b"] {
        state
            .map(json!({"type":"input_audio_buffer.committed","item_id":id}))
            .unwrap();
    }
    state.map(done("a")).unwrap();
    assert_eq!(state.pending.len(), 1);
    assert_eq!(state.pending[0].event, "active");
    assert_eq!(state.pending[0].item.as_deref(), Some("b"));
    state.map(done("b")).unwrap();
    assert!(state.pending.is_empty());
}

#[tokio::test]
async fn refuses_unconfirmed_session_and_insecure_endpoint() {
    let cfg = ProviderConfig::new(PROVIDER, MODEL)
        .with_api_key("test")
        .with_api_url("ws://example.org");
    assert!(build(&cfg).is_err());
    let (socket, mut peer) = Peer::pair();
    peer.reply(json!({"type":"error","error":{"code":"bad_format","message":"invalid format"}}))
        .await;
    let error = start(
        socket,
        options::prepare(req(Value::Null)).unwrap(),
        crate::asr::control::Control::default(),
    )
    .await
    .unwrap_err();
    assert_eq!(error.upstream.unwrap().code.as_deref(), Some("bad_format"));
    peer.expect("session.create").await;
    assert!(peer.rx.recv().await.is_none());
}

#[test]
fn wire_formats_match_the_realtime_api() {
    for (format, wire) in [
        (AudioFormat::Pcm16Le, "pcm"),
        (AudioFormat::WavPcm16Le, "wav"),
        (AudioFormat::Mp3, "mp3"),
        (AudioFormat::Ogg, "ogg"),
    ] {
        let mut request = req(Value::Null);
        request.format = format;
        let config = options::prepare(request).unwrap();
        let input = &config.payload["session"]["audio"]["input"];
        assert_eq!(input["format"], json!({"type":wire, "rate":16000}));
        assert!(input["turn_detection"].is_null());
    }
    let mut unsupported = req(Value::Null);
    unsupported.format = AudioFormat::Aac;
    assert!(options::prepare(unsupported).is_err());
}
