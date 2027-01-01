//! One process per installed artifact. Keep the first stream and video alive through B.
use orchest_protocol::{
    AudioFormat, ContentBlock, Message, RequestOptions, Role, StreamEvent, TranscribeRequest,
};
use orchest_provider::{
    asr, create_adapter_from_config, gen, tts::TtsOptions, ProviderConfig, ProviderRuntimeConfig,
};
use serde_json::json;
use std::env;
use tokio::sync::mpsc;

async fn generate(base: String, model: String, output: &str, phase: &str) {
    let mut input = json!({"provider":"volcengine","model":model,"prompt":phase,"output":output,
        "apiKey":"fixture-key","apiUrl":base,"timeoutMs":20000});
    if output == "music" {
        input["provider"] = json!("minimax");
        input["music"] = json!({"instrumental":true});
    }
    let result = gen::generate(input).await.unwrap();
    println!(
        "{}",
        json!({"phase":phase,"operation":output,"assets":result.assets})
    );
}

async fn exchange(session: &mut dyn orchest_protocol::RealtimeSession, phase: &str) {
    session
        .send(orchest_protocol::SessionInput::Audio(
            phase.as_bytes().to_vec().into(),
        ))
        .await
        .unwrap();
    let Some(StreamEvent::AudioDelta { data, .. }) = session.events().next().await else {
        panic!("missing realtime audio")
    };
    assert_eq!(data.as_ref(), phase.as_bytes());
}

#[tokio::main]
async fn main() {
    println!(
        "{}",
        json!({"identity":{"pid":std::process::id(),"path":env::current_exe().unwrap(),"version":env!("CARGO_PKG_VERSION")}})
    );
    let fixed = ProviderConfig::new("volcengine", "Private/A/vNext:7")
        .with_api_key("fixture-key")
        .with_api_url(env::var("FIXED").unwrap());
    let Err(error) = asr::build(&fixed, Some("streaming")) else {
        panic!("fixed ASR accepted a different model");
    };
    assert_eq!(error.code, orchest_protocol::ErrorCode::InvalidRequest);
    println!("{}", json!({"fixed_asr": "invalid_request"}));
    let mut retained = None;
    let mut active = None;
    for phase in ["A", "B", "rollback"] {
        let slot = if phase == "B" { "B" } else { "A" };
        let model = format!("Private/{slot}/vNext:7");
        let base = format!("{}/{slot}", env::var("HTTP").unwrap());
        let adapter = create_adapter_from_config(ProviderRuntimeConfig {
            model: format!("openai/chat/{model}"),
            api_key: Some("fixture-key".into()),
            api_key_env: None,
            api_url: Some(base.clone()),
            max_tokens: Some(32),
        })
        .unwrap();
        let (tx, mut rx) = mpsc::channel(16);
        let response = adapter
            .complete(
                &[Message {
                    role: Role::User,
                    content: vec![ContentBlock::Text(phase.into())],
                }],
                &[],
                &RequestOptions::default(),
                Some(tx),
            )
            .await
            .unwrap();
        let mut text = String::new();
        let mut done = false;
        while let Some(event) = rx.recv().await {
            match event {
                StreamEvent::Text { delta } => text.push_str(&delta),
                StreamEvent::Done { usage } => {
                    assert_eq!(usage.input_tokens, response.usage.input_tokens);
                    done = true;
                }
                _ => {}
            }
        }
        assert!(done);
        assert!(matches!(response.content.as_slice(), [ContentBlock::Text(s)] if *s == text));
        println!(
            "{}",
            json!({"phase":phase,"operation":"chat","text":text,"usage":response.usage})
        );
        let cfg = ProviderConfig::new("aliyun", &model)
            .with_api_key("fixture-key")
            .with_api_url(format!("{base}/asr"));
        let result = asr::build(&cfg, Some("batch"))
            .unwrap()
            .transcribe(TranscribeRequest {
                audio: b"pcm".to_vec().into(),
                format: AudioFormat::Mp3,
                language: None,
                options: json!({}),
            })
            .await
            .unwrap();
        let usage = result.voice_usage.unwrap();
        assert_eq!(usage.model, model);
        assert!(usage.cost_estimate.is_none());
        println!(
            "{}",
            json!({"phase":phase,"operation":"asr","text":result.text,"usage":usage})
        );
        let cfg = ProviderConfig::new("aliyun", &model)
            .with_api_key("fixture-key")
            .with_api_url(format!("{}/asr/{slot}", env::var("WSS").unwrap()));
        let mut session = asr::build(&cfg, Some("streaming"))
            .unwrap()
            .start_stream(orchest_protocol::StreamingTranscribeRequest {
                format: AudioFormat::Pcm,
                language: None,
                options: json!({"ca_cert_pem":env::var("CA").unwrap()}),
            })
            .await
            .unwrap();
        session
            .input
            .send(orchest_protocol::SessionInput::Audio(vec![0; 320].into()))
            .await
            .unwrap();
        drop(session.input);
        let mut transcript = String::new();
        while let Some(event) = session.events.next().await {
            if let StreamEvent::Transcript { text, .. } = event {
                transcript.push_str(&text);
            }
        }
        let usage = session.events.take_voice_usage().await.unwrap();
        assert_eq!(usage.model, model);
        assert!(usage.cost_estimate.is_none());
        println!(
            "{}",
            json!({"phase":phase,"operation":"streaming","text":transcript,"usage":usage})
        );
        let mut cfg = ProviderConfig::new("volcengine", &model)
            .with_api_key(format!("key-{slot}"))
            .with_api_url(format!("{}/omni/{slot}", env::var("WSS").unwrap()));
        cfg.options = json!({"app_id":slot,"resource_id":format!("resource-{slot}"),
            "speaker":format!("speaker-{slot}"),"ca_cert_pem":env::var("CA").unwrap()});
        let mut live = orchest_provider::realtime::build(&cfg).unwrap();
        exchange(live.as_mut(), phase).await;
        if phase == "A" {
            active = Some(live);
        } else {
            if let Some(mut previous) = active.take() {
                previous.close().await.unwrap();
                assert!(previous.events().next().await.is_none());
                exchange(live.as_mut(), phase).await;
            }
            live.close().await.unwrap();
            assert!(live.events().next().await.is_none());
        }
        println!(
            "{}",
            json!({"phase":phase,"operation":"realtime","text":phase})
        );
        for kind in ["image", "music"] {
            generate(base.clone(), model.clone(), kind, phase).await;
        }
        let video = tokio::spawn(generate(base, model, "video", phase));
        let options = TtsOptions::parse(json!({"provider":"volcengine","voice":format!("speaker-{slot}"),
            "format":"mp3","apiKey":"fixture-key","apiUrl":format!("{}/{slot}",env::var("WSS").unwrap()),
            "providerOptions":{"ca_cert_pem":env::var("CA").unwrap(),"resource_id":format!("resource-{slot}")}})).unwrap();
        let mut stream = options.stream_synthesize(phase.into()).await.unwrap();
        let Some(StreamEvent::AudioDelta { data, .. }) = stream.next().await else {
            panic!("no audio")
        };
        assert_eq!(data.as_ref(), format!("ID3{phase}").as_bytes());
        if phase == "A" {
            retained = Some((stream, video));
            continue;
        }
        let mut pending = vec![(phase, stream, video)];
        if phase == "B" {
            let (first, job) = retained.take().unwrap();
            pending.push(("A", first, job));
        }
        for (label, mut stream, job) in pending {
            assert!(matches!(
                stream.next().await,
                Some(StreamEvent::Done { .. })
            ));
            assert!(stream.next().await.is_none());
            let usage = stream.take_voice_usage().await.unwrap();
            job.await.unwrap();
            println!("{}", json!({"phase":label,"operation":"tts","usage":usage}));
        }
    }
}
