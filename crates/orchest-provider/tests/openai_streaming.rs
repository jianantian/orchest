#![cfg(feature = "http")]
use orchest_protocol::{
    ContentBlock, Message, RequestOptions, Role, StopReason, StreamEvent, ThinkingLevel, ToolDef,
};
use orchest_provider::{
    create_adapter_from_config,
    reasoning::{openai_streaming, Wire},
    ProviderRuntimeConfig,
};
use serde_json::json;

fn config(route: &str) -> ProviderRuntimeConfig {
    ProviderRuntimeConfig {
        model: format!("openai/{route}"),
        api_url: Some("https://api.openai.com".into()),
        max_tokens: Some(1024),
        ..Default::default()
    }
}
fn tool() -> ToolDef {
    ToolDef {
        name: "lookup".into(),
        description: "Return the current code".into(),
        input_schema: json!({"type":"object","properties":{},"additionalProperties":false}),
    }
}

#[tokio::test]
async fn joint_admission() {
    use ThinkingLevel::*;
    for model in [
        "gpt-6-luna",
        "gpt-5.4",
        "gpt-5.4-nano",
        "gpt-5.4-mini",
        "gpt-5.5",
    ] {
        for route in [model.to_owned(), format!("chat/{model}")] {
            let mut c = config(&route);
            assert!(openai_streaming(&c, true, None).is_err());
            assert_eq!(
                openai_streaming(&c, false, None).unwrap().wire,
                Wire::Effort("medium".into())
            );
            let omitted = openai_streaming(&c, true, Some(Off));
            if model == "gpt-6-luna" {
                assert!(omitted.is_err());
            } else {
                assert_eq!(omitted.unwrap().wire, Wire::Omitted);
            }
            assert_eq!(
                openai_streaming(&c, true, Some(Disabled))
                    .unwrap()
                    .exact_levels,
                vec![Disabled]
            );
            c.api_key = Some("fake".into());
            let adapter = create_adapter_from_config(c).unwrap();
            let error = adapter
                .complete(&[], &[tool()], &RequestOptions::default(), None)
                .await
                .unwrap_err();
            assert_eq!(error.code.as_deref(), Some("unsupported_tool_reasoning"));
        }
        let mut c = config(&format!("responses/{model}"));
        let default = openai_streaming(&c, true, None).unwrap();
        assert_eq!(default.requested, None);
        assert_eq!(default.wire, Wire::Effort("medium".into()));
        for level in [Low, Medium, High, XHigh, Disabled] {
            assert!(openai_streaming(&c, true, Some(level))
                .unwrap()
                .exact_levels
                .contains(&level));
        }
        assert_eq!(
            openai_streaming(&c, true, Some(Max)).is_ok(),
            model == "gpt-6-luna"
        );
        c.api_url = Some("https://proxy.invalid".into());
        assert!(openai_streaming(&c, true, Some(Medium)).is_err());
    }
}

#[tokio::test]
#[ignore = "billed OpenAI requests, requires OPENAI_API_KEY"]
async fn live_responses() {
    let adapter = create_adapter_from_config(config("responses/gpt-6-luna")).unwrap();
    for thinking in [
        ThinkingLevel::default(),
        ThinkingLevel::Low,
        ThinkingLevel::High,
        ThinkingLevel::XHigh,
        ThinkingLevel::Max,
        ThinkingLevel::Disabled,
        ThinkingLevel::Off,
    ] {
        let opts = RequestOptions {
            thinking,
            ..Default::default()
        };
        let mut history=vec![Message{role:Role::User,content:vec![ContentBlock::Text("Call lookup exactly once with {}. After receiving the result reply only with the code.".into())]}];
        let (tx, mut rx) = tokio::sync::mpsc::channel(256);
        let first = adapter
            .complete(&history, &[tool()], &opts, Some(tx))
            .await
            .unwrap();
        assert_eq!(first.stop_reason, StopReason::ToolUse);
        assert!(first.usage.input_tokens > 0 && first.usage.output_tokens > 0);
        let id = first
            .content
            .iter()
            .find_map(|b| match b {
                ContentBlock::ToolUse { id, name, .. } if name == "lookup" => Some(id.clone()),
                _ => None,
            })
            .unwrap();
        let mut streamed = false;
        while let Some(e) = rx.recv().await {
            streamed |= matches!(e,StreamEvent::ToolUseEnd{id:ref i} if i==&id);
        }
        assert!(streamed);
        history.push(Message {
            role: Role::Assistant,
            content: first.content,
        });
        history.push(Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: id,
                content: json!("Q835"),
            }],
        });
        let last = adapter
            .complete(&history, &[tool()], &opts, None)
            .await
            .unwrap();
        assert_eq!(last.stop_reason, StopReason::EndTurn);
        assert!(last.usage.output_tokens > 0);
        assert!(last
            .content
            .iter()
            .any(|b| matches!(b,ContentBlock::Text(t) if t.contains("Q835"))));
        eprintln!("passed {thinking:?}");
    }
}
