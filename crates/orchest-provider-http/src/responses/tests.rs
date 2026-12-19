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
