#![cfg(feature = "http")]

use std::time::Duration;

use orchest_protocol::{ContentBlock, Message, RequestOptions, Role, StopReason, StreamEvent};
use orchest_provider::{create_adapter_from_config, ProviderRuntimeConfig};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

const CHAT: &str = r#"data: {"choices":[{"delta":{"content":"hello"},"finish_reason":"stop"}],"usage":{"prompt_tokens":7,"completion_tokens":2}}

data: [DONE]

"#;

const MESSAGES: &str = r#"event: message_start
data: {"message":{"usage":{"input_tokens":7}}}

event: content_block_start
data: {"index":0,"content_block":{"type":"text","text":""}}

event: content_block_delta
data: {"index":0,"delta":{"type":"text_delta","text":"hello"}}

event: content_block_stop
data: {"index":0}

event: message_delta
data: {"delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}

event: message_stop
data: {}

"#;

async fn serve_once(listener: TcpListener, path: &str, sse: &str, route: &str) -> Value {
    exchange(&listener, path, ("200 OK", sse), route, &[]).await
}

async fn exchange(
    listener: &TcpListener,
    path: &str,
    (status, sse): (&str, &str),
    route: &str,
    expected: &[String],
) -> Value {
    let (socket, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert_ne!(reader.read_line(&mut headers).await.unwrap(), 0, "{route}");
    }
    assert_eq!(
        headers.lines().next().unwrap(),
        format!("POST {path} HTTP/1.1"),
        "{route}"
    );
    for value in expected {
        assert!(headers.lines().any(|h| h == value), "{value}");
    }
    let size = headers
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().unwrap())
        })
        .unwrap();
    let mut body = vec![0; size];
    reader.read_exact(&mut body).await.unwrap();
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
        sse.len()
    );
    reader
        .get_mut()
        .write_all(response.as_bytes())
        .await
        .unwrap();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn unlisted_models_reach_builtin_chat_routes() {
    let model = "private/Team/vNext:Beta";
    let vendor_model = "anthropic/Team/vNext:Beta";
    let account = "accounts/Team/models/vNext-Beta";
    let chat = "/v1/chat/completions";
    let messages = "/v1/messages";
    let prompt = [Message {
        role: Role::User,
        content: vec![ContentBlock::Text("hi".into())],
    }];
    for (route, id, wire_model, path, sse) in [
        ("anthropic", model, model, messages, MESSAGES),
        ("deepseek", model, model, chat, CHAT),
        ("elss/messages", model, model, messages, MESSAGES),
        ("elss/chat", model, model, chat, CHAT),
        ("elss/anthropic", model, model, messages, MESSAGES),
        ("elss/openai", model, model, chat, CHAT),
        ("fireworks", account, account, chat, CHAT),
        (
            "fireworks",
            "vNext-Beta",
            "accounts/fireworks/models/vNext-Beta",
            chat,
            CHAT,
        ),
        ("minimax", model, model, "/anthropic/v1/messages", MESSAGES),
        ("openrouter", vendor_model, vendor_model, chat, CHAT),
        ("vercel", model, model, chat, CHAT),
        ("volcengine", model, model, "/v3/chat/completions", CHAT),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let adapter = create_adapter_from_config(ProviderRuntimeConfig {
            model: format!("{route}/{id}"),
            api_key: Some("test-key".into()),
            api_key_env: None,
            api_url: Some(format!("http://{}", listener.local_addr().unwrap())),
            max_tokens: Some(128),
        })
        .unwrap_or_else(|err| panic!("{route}: {err}"));
        let (tx, mut rx) = mpsc::channel(16);
        let options = RequestOptions::default();
        let (request, response) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(serve_once(listener, path, sse, route), async {
                adapter
                    .complete(&prompt, &[], &options, Some(tx))
                    .await
                    .unwrap_or_else(|err| panic!("{route}/{id}: {err}"))
            })
        })
        .await
        .unwrap_or_else(|_| panic!("{route} timed out"));
        assert_eq!(request["model"], wire_model, "{route}");
        assert_eq!(request["stream"], true, "{route}");
        let mut streamed = String::new();
        while let Ok(event) = rx.try_recv() {
            if let StreamEvent::Text { delta } = event {
                streamed.push_str(&delta);
            }
        }
        assert_eq!(streamed, "hello", "{route}");
        assert!(
            matches!(response.content.as_slice(), [ContentBlock::Text(text)] if text == "hello"),
            "{route}"
        );
        assert_eq!(response.stop_reason, StopReason::EndTurn, "{route}");
        let usage = response.usage;
        assert_eq!(
            (usage.input_tokens, usage.output_tokens, usage.cost_usd),
            (7, 2, None),
            "{route}"
        );
    }
}

#[tokio::test]
async fn discovery_cannot_gate_or_trigger_an_explicit_chat() {
    use orchest_protocol::ErrorCode;
    use orchest_provider::discovery::ModelDiscovery;
    for (provider, path, sse) in [
        ("openai", "/v1/chat/completions", CHAT),
        ("anthropic", "/v1/messages", MESSAGES),
    ] {
        for timeout in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let mut discovery = ModelDiscovery::new(provider, "fixture")
                .unwrap()
                .with_endpoint(&format!("{base}/v1/models"))
                .unwrap()
                .with_timeout(Duration::from_millis(if timeout { 200 } else { 3000 }));
            let list = async {
                let (socket, _) = listener.accept().await.unwrap();
                let mut socket = BufReader::new(socket);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    assert_ne!(socket.read_line(&mut headers).await.unwrap(), 0);
                }
                assert!(headers.starts_with("GET /v1/models HTTP/1.1"));
                if !timeout {
                    let body = r#"{"data":[{"id":"another"}],"has_more":false}"#;
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len(),
                    );
                    socket.get_mut().write_all(reply.as_bytes()).await.unwrap();
                }
                socket
            };
            let (socket, result) = tokio::time::timeout(Duration::from_secs(5), async {
                tokio::join!(list, discovery.next_page())
            })
            .await
            .unwrap();
            drop(socket);
            if timeout {
                assert_eq!(result.unwrap_err().code, ErrorCode::Timeout);
            } else {
                assert_eq!(result.unwrap().unwrap().models[0].id, "another");
            }
            let model = "Private/Unlisted:v1";
            let adapter = create_adapter_from_config(ProviderRuntimeConfig {
                model: format!("{provider}/{model}"),
                api_key: Some("fixture".into()),
                api_key_env: None,
                api_url: Some(base),
                max_tokens: Some(128),
            })
            .unwrap();
            let options = RequestOptions::default();
            let (body, result) = tokio::time::timeout(Duration::from_secs(5), async {
                tokio::join!(
                    serve_once(listener, path, sse, provider),
                    adapter.complete(&[], &[], &options, None)
                )
            })
            .await
            .unwrap();
            assert_eq!(body["model"], model);
            assert_eq!(result.unwrap().usage.input_tokens, 7);
        }
    }
}

const CALL: &str = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","type":"function","function":{"name":"probe","arguments":"{}"}}]},"finish_reason":"tool_calls"}]}

data: [DONE]

"#;
async fn conversation(
    route: &str,
    session: &str,
    path: &str,
    options: RequestOptions,
) -> Vec<Value> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let go = route.starts_with("opencode-go/");
    let config = ProviderRuntimeConfig {
        model: route.into(),
        api_key: Some(format!("secret-{session}")),
        api_key_env: None,
        api_url: Some(format!(
            "http://{}{}",
            listener.local_addr().unwrap(),
            if go { "/inference/go" } else { "" }
        )),
        max_tokens: Some(128),
    };
    let mut headers = vec![format!("authorization: Bearer secret-{session}")];
    let adapter = if go {
        headers.extend([
            "user-agent: test/1".into(),
            format!("x-opencode-session: {session}"),
        ]);
        orchest_provider::create_opencode_go_adapter(config, Default::default(), "test/1", session)
    } else {
        create_adapter_from_config(config)
    }
    .unwrap();
    let mut history = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text("probe".into())],
    }];
    let tools = [orchest_protocol::ToolDef {
        name: "probe".into(),
        description: "probe".into(),
        input_schema: serde_json::json!({"type":"object"}),
    }];
    let mut requests = Vec::new();
    for (status, sse) in [
        ("200 OK", CALL),
        ("200 OK", CHAT),
        ("401 Unauthorized", "secret-"),
        ("429 Too Many Requests", "secret-"),
    ] {
        if !go && status != "200 OK" {
            break;
        }
        let (tx, _rx) = mpsc::channel(32);
        let (body, response) = tokio::join!(
            exchange(&listener, path, (status, sse), route, &headers),
            adapter.complete(&history, &tools, &options, Some(tx))
        );
        assert_eq!(body["stream"], true);
        if go {
            assert_eq!(body["model"], "vendor/new");
        }
        if status != "200 OK" {
            let error = response.unwrap_err();
            assert!(!format!("{error:?}").contains("secret-"));
            assert_eq!(error.status, Some(status[..3].parse().unwrap()));
            continue;
        }
        let result = response.unwrap();
        if requests.is_empty() {
            assert!(matches!(&result.content[0],ContentBlock::ToolUse{id,..} if id=="c1"));
            history.push(Message {
                role: Role::Assistant,
                content: result.content,
            });
            history.push(Message {
                role: Role::Tool,
                content: vec![ContentBlock::ToolResult {
                    tool_use_id: "c1".into(),
                    content: "ok".into(),
                }],
            });
        } else {
            assert_eq!(body["messages"][2]["tool_call_id"], "c1");
            assert!(body["messages"][2]["content"].to_string().contains("ok"));
            assert_eq!(result.stop_reason, StopReason::EndTurn);
        }
        requests.push(body);
    }
    requests
}

#[tokio::test]
async fn go_conversations_are_isolated() {
    let run = |session| {
        conversation(
            "opencode-go/chat/vendor/new",
            session,
            "/inference/go/v1/chat/completions",
            RequestOptions::default(),
        )
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(run("one"), run("two"))
    })
    .await
    .unwrap();
    assert!(
        orchest_provider::create_adapter("opencode-go/messages/x", Some("fixture".into())).is_err()
    );
}

#[tokio::test]
async fn reasoning_preview_matches_both_streamed_steps() {
    use orchest_protocol::ThinkingLevel::*;
    use orchest_provider::reasoning::{preflight, Control, Wire};
    let config = |model: &str| ProviderRuntimeConfig {
        model: model.into(),
        api_key: None,
        api_key_env: None,
        api_url: None,
        max_tokens: None,
    };
    let defaults = RequestOptions::default();
    assert_eq!(defaults.thinking, Medium);
    assert_eq!(
        preflight(&config("openai/chat/gpt-4o"), None, &defaults)
            .unwrap()
            .control,
        Control::Fixed
    );
    for (model, level, wire, exact) in [
        (
            "deepseek/chat/deepseek-flash",
            Medium,
            Wire::Effort("high".into()),
            false,
        ),
        ("deepseek/chat/deepseek-flash", Off, Wire::Disabled, true),
        (
            "deepseek/chat/deepseek-flash",
            Max,
            Wire::Effort("max".into()),
            true,
        ),
        (
            "deepseek/chat/deepseek-flash",
            Minimal,
            Wire::Effort("low".into()),
            false,
        ),
        ("openai/chat/o3-mini", Low, Wire::Effort("low".into()), true),
        ("openai/chat/o3-mini", Off, Wire::Omitted, false),
        (
            "openai/chat/o3-mini",
            XHigh,
            Wire::Effort("high".into()),
            false,
        ),
        (
            "openai/chat/o3-future",
            Medium,
            Wire::Effort("medium".into()),
            false,
        ),
        (
            "opencode-go/chat/vendor/new",
            High,
            Wire::Effort("high".into()),
            false,
        ),
    ] {
        let mut options = defaults.clone();
        options.thinking = level;
        let plan = preflight(&config(model), None, &options).unwrap();
        assert_eq!(plan.exact(), exact, "{model} {plan:?}");
        assert_eq!(plan.wire, wire);
        if model.ends_with("future") || model.ends_with("new") {
            assert_eq!(plan.control, Control::Unknown);
        }
        let path = if model.starts_with("opencode-go") {
            "/inference/go/v1/chat/completions"
        } else {
            "/v1/chat/completions"
        };
        let bodies = tokio::time::timeout(
            Duration::from_secs(5),
            conversation(model, "reason", path, options),
        )
        .await
        .unwrap();
        assert_eq!(bodies.len(), 2);
        for body in bodies {
            match &wire {
                Wire::Disabled => assert_eq!(body["thinking"]["type"], "disabled"),
                Wire::Effort(value) => assert_eq!(body["reasoning_effort"], value.as_str()),
                Wire::Omitted => assert!(body.get("reasoning_effort").is_none()),
                _ => panic!(),
            }
        }
    }
}
