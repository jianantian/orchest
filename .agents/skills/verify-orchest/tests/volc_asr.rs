use orchest_protocol::{AudioFormat, SessionInput, StreamEvent, StreamingTranscribeRequest};
use orchest_provider::{asr, ProviderConfig};
use serde_json::json;

#[tokio::main]
async fn main() {
    let mut cfg = ProviderConfig::new("volcengine", "bigmodel")
        .with_api_key("fixture-key")
        .with_api_url(std::env::var("WSS").unwrap());
    cfg.options = json!({"resource_id":"private-resource"});
    let mut session = asr::build(&cfg, Some("streaming"))
        .unwrap()
        .start_stream(StreamingTranscribeRequest {
            format: AudioFormat::Pcm,
            language: None,
            options: json!({}),
        })
        .await
        .unwrap();
    session
        .input
        .send(SessionInput::Audio(vec![0; 320].into()))
        .await
        .unwrap();
    drop(session.input);
    let mut text = String::new();
    while let Some(event) = session.events.next().await {
        match event {
            StreamEvent::Transcript { text: value, .. } => text.push_str(&value),
            StreamEvent::Error { error, .. } => panic!("{error}"),
            _ => {}
        }
    }
    assert_eq!(text, "fixture");
    let usage = session.events.take_voice_usage().await.unwrap();
    assert_eq!(usage.model, "bigmodel");
    assert_eq!(usage.audio_duration_ms.as_ref().unwrap().value, 500);
    assert!(usage.cost_estimate.is_none());
    println!("{}", json!({"text":text,"usage":usage}));
}
