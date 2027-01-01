#![cfg(feature = "http")]
//! Live Aliyun Qwen4 verification through the provider wall (issue #462).
//!
//! ```sh
//! DASHSCOPE_API_KEY=sk-... cargo test -p orchest-provider --features llm \
//!   --test aliyun_qwen4_live -- --ignored
//! ```
//!
//! Each model bills two completions: one streaming thinking completion and one
//! tool-call round trip (two requests). No automatic retries — a provider
//! failure remains failed evidence.

use orchest_protocol::{
    ContentBlock, Message, RequestOptions, Role, StopReason, StreamEvent, ThinkingLevel, ToolDef,
};
use orchest_provider::{ProviderConfig, Registry};
use tokio::sync::mpsc;

const DEADLINE: std::time::Duration = std::time::Duration::from_secs(120);

fn config(model_id: &str) -> ProviderConfig {
    let key = std::env::var("DASHSCOPE_API_KEY").expect("DASHSCOPE_API_KEY must be set");
    let (provider, model) = model_id.split_once('/').expect("provider/model id");
    ProviderConfig::new(provider, model)
        .with_api_key(key)
        .with_max_tokens(2048)
}

fn user(text: &str) -> Message {
    Message {
        role: Role::User,
        content: vec![ContentBlock::Text(text.into())],
    }
}

async fn exercise(model_id: &str) {
    let reg = Registry::with_builtin();
    let adapter = reg
        .chat()
        .id(model_id)
        .build(&config(model_id))
        .expect("identity pick builds the aliyun adapter");

    // 1. Streaming thinking completion: reasoning deltas + correct answer +
    //    positive reasoning token usage.
    let opts = RequestOptions {
        thinking: ThinkingLevel::Medium,
        ..Default::default()
    };
    let messages = [user(
        "9.11 和 9.9 哪个大？只输出较大的那个数字，不要输出任何其他内容。",
    )];
    let (tx, mut rx) = mpsc::channel(256);
    // Drain concurrently: the SSE core applies bounded backpressure
    // (`send().await`), so awaiting `complete` before consuming can deadlock
    // on long streams. Dropping the timed-out future closes the channel.
    let (response, (thinking, text)) = tokio::join!(
        tokio::time::timeout(DEADLINE, adapter.complete(&messages, &[], &opts, Some(tx))),
        async {
            let mut thinking = String::new();
            let mut text = String::new();
            while let Some(ev) = rx.recv().await {
                match ev {
                    StreamEvent::Thinking { delta } => thinking.push_str(&delta),
                    StreamEvent::Text { delta } => text.push_str(&delta),
                    _ => {}
                }
            }
            (thinking, text)
        }
    );
    let response = response
        .expect("thinking completion timed out")
        .expect("thinking completion");
    assert_eq!(response.stop_reason, StopReason::EndTurn);
    assert!(response.usage.input_tokens > 0);
    assert!(response.usage.output_tokens > 0);
    assert!(
        response.usage.reasoning_tokens > 0,
        "reasoning tokens reported: {:?}",
        response.usage
    );
    assert!(!thinking.is_empty(), "thinking deltas streamed");
    assert_eq!(
        text.trim(),
        "9.9",
        "model must output only the larger number"
    );

    // 2. Tool-call round trip: real tool_use stop, then a second completion
    //    that consumes the replayed tool result.
    let tools = [ToolDef {
        name: "get_weather".into(),
        description: "查询指定城市的当前天气".into(),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {"city": {"type": "string", "description": "城市名"}},
            "required": ["city"],
        }),
    }];
    let opts = RequestOptions {
        thinking: ThinkingLevel::Off,
        ..Default::default()
    };
    let messages = [user("北京现在天气怎么样？请使用工具查询。")];
    let first = tokio::time::timeout(DEADLINE, adapter.complete(&messages, &tools, &opts, None))
        .await
        .expect("tool round 1 timed out")
        .expect("tool round 1");
    assert_eq!(first.stop_reason, StopReason::ToolUse);
    let (id, name, input) = first
        .content
        .iter()
        .find_map(|b| match b {
            ContentBlock::ToolUse { id, name, input } => {
                Some((id.clone(), name.clone(), input.clone()))
            }
            _ => None,
        })
        .expect("tool use block");
    assert_eq!(name, "get_weather");
    assert_eq!(input["city"], "北京");

    let mut history = messages.to_vec();
    history.push(Message {
        role: Role::Assistant,
        content: first.content.clone(),
    });
    history.push(Message {
        role: Role::Tool,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: id,
            content: serde_json::json!({"city": "北京", "weather": "晴", "temp_c": -2}),
        }],
    });
    let second = tokio::time::timeout(DEADLINE, adapter.complete(&history, &tools, &opts, None))
        .await
        .expect("tool round 2 timed out")
        .expect("tool round 2");
    assert_eq!(second.stop_reason, StopReason::EndTurn);
    let answer: String = second
        .content
        .iter()
        .map(|b| match b {
            ContentBlock::Text(t) => t.clone(),
            _ => String::new(),
        })
        .collect();
    assert!(
        answer.contains("晴") || answer.contains("-2"),
        "final answer uses the tool result: {answer}"
    );
}

#[tokio::test]
#[ignore = "requires DASHSCOPE_API_KEY and bills two qwen4-max completions"]
async fn live_aliyun_qwen4_max() {
    exercise("aliyun/qwen4-max").await;
}

#[tokio::test]
#[ignore = "requires DASHSCOPE_API_KEY and bills two qwen4-35b-a3b completions"]
async fn live_aliyun_qwen4_35b_a3b() {
    exercise("aliyun/qwen4-35b-a3b").await;
}
