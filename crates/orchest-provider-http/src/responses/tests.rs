use super::*;
use crate::{
    providers::anthropic::test_util::{serve_sse_once, serve_sse_once_capture, serve_status},
    StopReason, ThinkingLevel,
};

fn fixture(endpoint: String) -> Adapter {
    Adapter {
        provider: "openai",
        target: crate::routing::Target::new(
            format!("{endpoint}/v1/responses"),
            &[("authorization", "Bearer secret".into())],
        )
        .unwrap(),
        model: "gpt-6-luna".into(),

        max_tokens: None,
        facts: ChatModelFacts::default(),
        caps: ModelCapabilities {
            reasoning: crate::ReasoningCapability {
                efforts: crate::reasoning::streaming_plan("gpt-6-luna", true, true, None)
                    .unwrap()
                    .exact_levels,
                ..Default::default()
            },
            ..Default::default()
        },
    }
}
const CALL: &str = r#"data: {"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","id":"fc","call_id":"call","name":"lookup"}}

data: {"type":"response.function_call_arguments.delta","output_index":1,"delta":"{}"}

data: {"type":"response.output_item.done","output_index":1,"item":{"type":"function_call","call_id":"call"}}

data: {"type":"response.completed","response":{"output":[{"type":"reasoning","encrypted_content":"opaque","summary":[]},{"type":"function_call","call_id":"call","name":"lookup","arguments":"{}"}],"usage":{"input_tokens":31,"output_tokens":12,"output_tokens_details":{"reasoning_tokens":4},"input_tokens_details":{"cached_tokens":3}}}}

"#;
const TEXT: &str = r#"data: {"type":"response.output_text.delta","delta":"好"}

data: {"type":"response.completed","response":{"output":[{"type":"message","content":[{"type":"output_text","text":"好"}]}],"usage":{"input_tokens":50,"output_tokens":1}}}

"#;

fn body(request: String) -> Value {
    assert!(request.starts_with("POST /v1/responses "));
    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
}

#[tokio::test]
async fn round_trip() {
    let tools = [ToolDef {
        name: "lookup".into(),
        description: "lookup".into(),
        input_schema: json!({"type":"object"}),
    }];
    let opts = RequestOptions::default();
    let (url, request) = serve_sse_once_capture(CALL).await;
    let (tx, mut rx) = mpsc::channel(8);
    let first = fixture(url)
        .complete(&[], &tools, &opts, Some(tx))
        .await
        .unwrap();
    let b = body(request.await.unwrap());
    assert_eq!(b["store"], false);
    assert_eq!(b["stream"], true);
    assert_eq!(b["reasoning"]["effort"], "medium");
    assert_eq!(b["tools"][0]["name"], "lookup");
    assert_eq!(b["include"][0], "reasoning.encrypted_content");
    assert_eq!(first.stop_reason, StopReason::ToolUse);
    assert_eq!(first.usage.reasoning_tokens, 4);
    assert_eq!(first.usage.cache_read_tokens, 3);
    assert!(matches!(rx.recv().await,Some(StreamEvent::ToolUseStart{id,..}) if id=="call"));
    assert!(
        matches!(rx.recv().await,Some(StreamEvent::ToolUseArgsChunk{id,delta}) if id=="call" && delta=="{}")
    );
    assert!(matches!(rx.recv().await,Some(StreamEvent::ToolUseEnd{id}) if id=="call"));
    assert!(matches!(rx.recv().await,Some(StreamEvent::Done{usage}) if usage==first.usage));
    let history = [
        Message {
            role: Role::Assistant,
            content: first.content,
        },
        Message {
            role: Role::Tool,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: "call".into(),
                content: json!("result"),
            }],
        },
    ];
    assert!(input(&history[..1]).is_err());
    assert!(input(&history[1..]).is_err());
    let (url, request) = serve_sse_once_capture(TEXT).await;
    let (tx, mut rx) = mpsc::channel(8);
    let last = fixture(url)
        .complete(&history, &tools, &opts, Some(tx))
        .await
        .unwrap();
    let b = body(request.await.unwrap());
    assert_eq!(b["input"][0]["encrypted_content"], "opaque");
    assert_eq!(b["input"][1]["call_id"], "call");
    assert_eq!(
        b["input"][2],
        json!({"type":"function_call_output","call_id":"call","output":"result"})
    );
    assert_eq!(last.stop_reason, StopReason::EndTurn);
    assert_eq!(last.content, vec![ContentBlock::Text("好".into())]);
    assert!(matches!(rx.recv().await,Some(StreamEvent::Text{delta}) if delta=="好"));
}

#[test]
fn effort_wire() {
    use ThinkingLevel::*;
    for (thinking, expected) in [
        (Disabled, "none"),
        (Low, "low"),
        (Medium, "medium"),
        (High, "high"),
        (XHigh, "xhigh"),
        (Max, "max"),
        (Off, ""),
    ] {
        let b = fixture(String::new())
            .request(
                &[],
                &[],
                &RequestOptions {
                    thinking,
                    ..Default::default()
                },
            )
            .unwrap();
        if thinking == Off {
            assert!(b.get("reasoning").is_none());
        } else {
            assert_eq!(b["reasoning"]["effort"], expected);
        }
    }
}

#[tokio::test]
async fn redacted_failures() {
    for url in [
        serve_status(400, "secret").await,
        serve_sse_once("data: {\"type\":\"response.failed\",\"message\":\"secret\"}\n\n").await,
        serve_sse_once("data: secret\n\n").await,
        serve_sse_once("data: {\"type\":\"response.created\"}\n\n").await,
    ] {
        let err = fixture(url)
            .complete(&[], &[], &RequestOptions::default(), None)
            .await
            .unwrap_err();
        assert!(!format!("{err:?}").contains("secret"));
    }
}

#[tokio::test]
async fn summary_delta_and_phase_replay_without_duplicating_snapshot() {
    let events = r#"data: {"type":"response.reasoning_summary_text.delta","output_index":0,"summary_index":0,"delta":"检查"}

data: {"type":"response.reasoning_summary_text.done","output_index":0,"summary_index":0,"text":"检查"}

data: {"type":"response.completed","response":{"status":"completed","output":[{"type":"reasoning","summary":[{"type":"summary_text","text":"检查"}],"encrypted_content":"opaque"},{"type":"message","phase":"commentary","content":[{"type":"output_text","text":"working"},{"type":"output_text","text":"still working"}]},{"type":"message","content":[{"type":"output_text","text":"ok"}]}],"usage":{"input_tokens":5,"output_tokens":7}}}

"#;
    let (url, request) = serve_sse_once_capture(events).await;
    let opts = RequestOptions {
        generation: Some(Box::new(orchest_protocol::GenerationOptions {
            reasoning_summary: Some(orchest_protocol::ReasoningSummary::Auto),
            ..Default::default()
        })),
        ..Default::default()
    };
    let (tx, mut rx) = mpsc::channel(8);
    let response = fixture(url)
        .complete(&[], &[], &opts, Some(tx))
        .await
        .unwrap();
    let sent = body(request.await.unwrap());
    assert_eq!(
        sent["reasoning"],
        json!({"effort":"medium","summary":"auto"})
    );
    assert!(matches!(rx.recv().await, Some(StreamEvent::ThinkingStart)));
    assert!(matches!(rx.recv().await,Some(StreamEvent::Thinking{delta}) if delta=="检查"));
    assert!(matches!(
        rx.recv().await,
        Some(StreamEvent::ThinkingEnd { .. })
    ));
    assert!(matches!(rx.recv().await, Some(StreamEvent::Done { .. })));
    assert!(rx.recv().await.is_none());
    assert!(
        matches!(&response.content[0],ContentBlock::Thinking{text:Some(text),..} if text=="检查")
    );
    let replay = input(&[Message {
        role: Role::Assistant,
        content: response.content,
    }])
    .unwrap();
    assert_eq!(replay[0]["encrypted_content"], "opaque");
    assert_eq!(replay[0]["summary"][0]["text"], "检查");
    assert_eq!(replay[1]["phase"], "commentary");
    assert_eq!(replay[2]["phase"], "commentary");
    assert!(replay[3].get("phase").is_none());
}

#[tokio::test]
async fn retain_optional_phase_when_terminal_message_omits_it() {
    let events = r#"data: {"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"m","phase":null}}

data: {"type":"response.output_item.done","output_index":0,"item":{"type":"message","id":"m","phase":"commentary"}}

data: {"type":"response.completed","response":{"output":[{"type":"message","content":[{"type":"output_text","text":"working"}]}],"usage":{"input_tokens":1,"output_tokens":1}}}

"#;
    let response = fixture(serve_sse_once(events).await)
        .complete(&[], &[], &RequestOptions::default(), None)
        .await
        .unwrap();
    assert!(
        matches!(&response.content[0], ContentBlock::AssistantPhase(label) if label == "commentary")
    );
}

#[tokio::test]
async fn duplicate_argument_completion_cannot_authorize_a_call() {
    let events = r#"data: {"type":"response.output_item.added","output_index":0,"item":{"type":"function_call","call_id":"c","name":"lookup"}}

data: {"type":"response.function_call_arguments.delta","output_index":0,"delta":"{}"}

data: {"type":"response.function_call_arguments.done","output_index":0,"arguments":"{}"}

data: {"type":"response.function_call_arguments.done","output_index":0,"arguments":"{}"}

data: {"type":"response.output_item.done","output_index":0,"item":{"type":"function_call","call_id":"c"}}

data: {"type":"response.completed","response":{"output":[{"type":"function_call","call_id":"c","name":"lookup","arguments":"{}"}],"usage":{"input_tokens":1,"output_tokens":1}}}

"#;
    assert!(fixture(serve_sse_once(events).await)
        .complete(&[], &[], &RequestOptions::default(), None)
        .await
        .is_err());
}
