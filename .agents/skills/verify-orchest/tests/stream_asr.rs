use orchest_protocol::{
    AudioFormat, SessionInput, StreamEvent, StreamingTranscribeRequest, TranscriptStability,
    VoiceOutcome,
};
use orchest_provider::{asr, ProviderConfig};
use serde_json::json;

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let provider = args.next().unwrap();
    let model = args.next().unwrap();
    let options = serde_json::from_str(&args.next().unwrap()).unwrap();
    let cfg = ProviderConfig::new(provider, model)
        .with_api_key("fixture-key")
        .with_api_url(std::env::var("WSS").unwrap());
    let mut session = asr::build(&cfg, Some("streaming"))
        .unwrap()
        .start_stream(StreamingTranscribeRequest {
            format: AudioFormat::Pcm,
            language: None,
            options,
        })
        .await
        .unwrap();
    session
        .input
        .send(SessionInput::Audio(vec![0; 320].into()))
        .await
        .unwrap();
    drop(session.input);

    let mut committed = Vec::new();
    while let Some(event) = session.events.next().await {
        match event {
            StreamEvent::Transcript {
                text,
                stability: TranscriptStability::Committed,
                ..
            } => committed.push(text),
            StreamEvent::Error { error, .. } => panic!("{error}"),
            _ => {}
        }
    }
    let usage = session.events.take_voice_usage().await.unwrap();
    assert_eq!(usage.outcome, VoiceOutcome::Completed);
    assert!(usage.cost_estimate.is_none());
    println!("{}", json!({"committed": committed, "usage": usage}));
}
