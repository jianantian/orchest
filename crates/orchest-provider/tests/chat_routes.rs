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
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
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
