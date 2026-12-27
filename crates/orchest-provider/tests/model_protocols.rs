#![cfg(feature = "http")]
#[path = "model_protocols/conformance.rs"]
mod conformance;
#[path = "model_protocols/explicit.rs"]
mod explicit;
use orchest_protocol::{
    ChatModel, ContentBlock, Message, Modality, RequestOptions, Role, StopReason, StreamEvent,
    ThinkingLevel, ToolDef,
};
use orchest_provider::{
    discovery::ModelPage,
    reasoning::Wire,
    routing::{Api, Deployment, Requirements},
};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::mpsc,
};

fn listing(preferred: &str) -> Value {
    json!({"data":[
        {"id":"chat/team/alpha","recommended_api":preferred,
         "capabilities":{"reasoning":{"effort":["none","medium","high"]},"tools":{"supported":true}},
         "limit":{"context":8192,"output":2048},
         "api":{
            "responses":{"base_url":"https://untrusted.invalid/stolen","capabilities":{"reasoning":{"effort":["medium"]}},"limit":{"output":512}},
            "messages":{"modalities":{"input":["text","image/png"]}},
            "chat-completions":{"compatibility":{"reasoning_field":"reasoning_content"}}
         }},
        {"id":"duo","capabilities":{"tools":{"supported":true}},"api":{
            "messages":{"capabilities":{"streaming":false}},
            "chat-completions":{"capabilities":{"tools":{"supported":false}}}
        }},
        {"id":"gpt-6-luna","recommended_api":"responses","modalities":{"input":["text","image/jpeg","image/png","application/pdf"]},
         "limit":{"context":1050000,"input":922000,"output":128000},"capabilities":{"tools":{"supported":true},"reasoning":{"supported":true,"effort":["none","low","medium","high","xhigh","max"]}},
         "api":{"responses":{"capabilities":{"tools":{"strict":true}}}}},
        {"id":"legacy"}
    ]})
}

async fn exchange(listener: &TcpListener, body: &str, status: &str) -> (String, Value) {
    let (socket, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert_ne!(reader.read_line(&mut headers).await.unwrap(), 0);
    }
    let len = headers
        .lines()
        .find_map(|l| l.strip_prefix("content-length: "))
        .map_or(0, |s| s.parse().unwrap());
    let mut data = vec![0; len];
    reader.read_exact(&mut data).await.unwrap();
    let response=format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: text/event-stream\r\n\r\n{body}",body.len());
    reader
        .get_mut()
        .write_all(response.as_bytes())
        .await
        .unwrap();
    (headers, serde_json::from_slice(&data).unwrap_or_default())
}
async fn discover(server: &TcpListener, deployment: &Deployment, preferred: &str) -> ModelPage {
    let mut listing_client = deployment.discovery().unwrap();
    let data = listing(preferred).to_string();
    let ((headers, _), page) = tokio::join!(
        exchange(server, &data, "200 OK"),
        listing_client.next_page()
    );
    assert!(headers.starts_with("GET /v1/models "));
    page.unwrap().unwrap()
}
fn service(server: &TcpListener, provider: &str, key: &str) -> Deployment {
    Deployment::new(provider, key)
        .unwrap()
        .with_base_url(&format!("http://{}", server.local_addr().unwrap()))
        .unwrap()
}
fn requirements() -> Requirements {
    Requirements {
        tools: true,
        ..Default::default()
    }
}

#[tokio::test]
async fn matrix() {
    let s = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let d = service(&s, "opencode-go", "secret");
    let page = discover(&s, &d, "chat-completions").await;
    assert_eq!(
        page.models[0].recommended_api.as_deref(),
        Some("chat-completions")
    );
    assert!(page.models[0].api.as_ref().unwrap()["responses"]["base_url"].is_string());
    let id = "chat/team/alpha";
    let routes = d.routes(Some(&page), id).unwrap();
    assert_eq!(routes.available().len(), 3);
    assert_eq!(routes.recommended(), Some(Api::Chat));
    let mut req = requirements();
    assert_eq!(routes.preflight(&req).unwrap().route().api, Api::Chat);
    req.api = Some(Api::Responses);
    let plan = routes.preflight(&req).unwrap();
    assert_eq!(plan.wire(), &Wire::Effort("medium".into()));
    assert_eq!(plan.route().max_output_tokens, Some(512));
    assert_eq!(plan.route().context_window, Some(8192));
    assert!(plan.bind(None).is_err());
    req.effort = Some(ThinkingLevel::High);
    assert!(routes.preflight(&req).is_err());
    req.api = None;
    req.inputs.push(Modality::Image);
    assert_eq!(routes.preflight(&req).unwrap().route().api, Api::Messages);
    req.inputs.push(Modality::Audio);
    assert!(routes.preflight(&req).is_err());
    req = Requirements {
        effort: Some(ThinkingLevel::Off),
        ..requirements()
    };
    let solo = d.routes(Some(&page), "gpt-6-luna").unwrap();
    assert_eq!(solo.available().len(), 1);
    assert_eq!(solo.available()[0].max_input_tokens, Some(922000));
    assert_eq!(
        solo.available()[0].inputs,
        [Modality::Text, Modality::Image]
    );
    assert_eq!(solo.preflight(&req).unwrap().wire(), &Wire::Omitted);
    req.effort = Some(ThinkingLevel::Disabled);
    assert_eq!(solo.preflight(&req).unwrap().wire(), &Wire::Disabled);
    req.api = Some(Api::Chat);
    assert!(solo.preflight(&req).is_err());
    assert!(d.routes(Some(&page), "legacy").is_err());
    assert!(service(&s, "opencode-go", "other")
        .routes(Some(&page), id)
        .is_err());
    let new = discover(&s, &d, "unknown").await;
    let tie = d.routes(Some(&new), id).unwrap();
    assert_eq!(
        tie.preflight(&requirements()).unwrap().route().api,
        Api::Responses
    );
    req = Requirements {
        max_tokens: Some(1024),
        ..requirements()
    };
    assert_eq!(tie.preflight(&req).unwrap().route().api, Api::Messages);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(30), s.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn split_capabilities_reject_before_any_model_dispatch() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let go = service(&server, "opencode-go", "go-key");
    let page = discover(&server, &go, "unknown").await;
    let duo = go.routes(Some(&page), "duo").unwrap();
    assert_eq!(duo.available().len(), 2);
    let chat = duo.available().iter().find(|r| r.api == Api::Chat).unwrap();
    let messages = duo
        .available()
        .iter()
        .find(|r| r.api == Api::Messages)
        .unwrap();
    assert!(chat.streaming && !chat.tools);
    assert!(!messages.streaming && messages.tools);

    let request = async {
        let result = duo.preflight(&Requirements {
            streaming: true,
            tools: true,
            effort: Some(ThinkingLevel::Off),
            ..Default::default()
        });
        // Exercise dispatch if a regression admits the incompatible request.
        if let Ok(plan) = &result {
            let model = plan.bind(Some(("client/1", "duo"))).unwrap();
            let _ = model.complete(&[], &[tool()], &plan.options(), None).await;
        }
        // A second discovery GET marks the end of the request without a sleep.
        go.discovery().unwrap().next_page().await.unwrap().unwrap();
        result.err()
    };
    let count_posts = async {
        let mut dispatch_count = 0;
        let data = listing("unknown").to_string();
        loop {
            let (headers, _) = exchange(&server, &data, "200 OK").await;
            if headers.starts_with("GET /v1/models ") {
                return dispatch_count;
            }
            assert!(headers.starts_with("POST "));
            dispatch_count += 1;
        }
    };
    let (error, dispatch_count) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(request, count_posts)
    })
    .await
    .expect("missing discovery request after preflight");
    assert_eq!(dispatch_count, 0);
    let err = error.expect("cannot union sibling capabilities");
    assert_eq!(err.code.as_deref(), Some("no_compatible_route"));
    assert!(err.message.contains("tools") && err.message.contains("streaming"));
}

fn frames(values: Vec<Value>) -> String {
    values
        .into_iter()
        .map(|v| {
            format!(
                "event: {}\ndata: {v}\n\n",
                v["type"].as_str().unwrap_or("message")
            )
        })
        .collect()
}

fn events(api: Api, call: bool) -> String {
    match api {
        Api::Chat => {
            let mut v = if call {
                vec![
                    json!({"choices":[{"delta":{"reasoning_content":"trace"}}]}),
                    json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","type":"function","function":{"name":"lookup","arguments":"{}"}}]}}]}),
                    json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
                ]
            } else {
                vec![json!({"choices":[{"delta":{"content":"ok"},"finish_reason":"stop"}]})]
            };
            v.push(json!({"choices":[],"usage":{"prompt_tokens":7,"completion_tokens":2}}));
            frames(v) + "data: [DONE]\n\n"
        }
        Api::Responses => {
            let item =
                json!({"type":"function_call","call_id":"c1","name":"lookup","arguments":"{}"});
            let (mut v, output) = if call {
                (
                    vec![
                        json!({"type":"response.output_item.added","output_index":1,"item":item}),
                        json!({"type":"response.function_call_arguments.delta","output_index":1,"delta":"{}"}),
                        json!({"type":"response.output_item.done","output_index":1,"item":item}),
                    ],
                    json!([{"type":"reasoning","encrypted_content":"opaque","summary":[]},item]),
                )
            } else {
                (
                    vec![json!({"type":"response.output_text.delta","delta":"ok"})],
                    json!([{"type":"message","content":[{"type":"output_text","text":"ok"}]}]),
                )
            };
            v.push(json!({"type":"response.completed","response":{"output":output,"usage":{"input_tokens":7,"output_tokens":2}}}));
            frames(v)
        }
        Api::Messages => {
            let mut v =
                vec![json!({"type":"message_start","message":{"usage":{"input_tokens":7}}})];
            if call {
                v.extend([
                    json!({"type":"content_block_start","content_block":{"type":"thinking"}}),
                    json!({"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"trace"}}),
                    json!({"type":"content_block_delta","delta":{"type":"signature_delta","signature":"s"}}),
                    json!({"type":"content_block_delta","delta":{"type":"signature_delta","signature":"ig"}}),
                    json!({"type":"content_block_stop"}),
                    json!({"type":"content_block_start","content_block":{"type":"tool_use","id":"c1","name":"lookup"}}),
                    json!({"type":"content_block_delta","delta":{"type":"input_json_delta","partial_json":"{}"}}),
                ]);
            } else {
                v.extend([
                    json!({"type":"content_block_start","content_block":{"type":"text"}}),
                    json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"ok"}}),
                ]);
            }
            let reason = if call { "tool_use" } else { "end_turn" };
            v.extend([json!({"type":"content_block_stop"}),json!({"type":"message_delta","delta":{"stop_reason":reason},"usage":{"output_tokens":2}}),json!({"type":"message_stop"})]);
            frames(v)
        }
        _ => unreachable!(),
    }
}

fn tool() -> ToolDef {
    ToolDef {
        name: "lookup".into(),
        description: "return the code".into(),
        input_schema: json!({"type":"object","properties":{},"additionalProperties":false}),
    }
}

async fn roundtrip(
    adapter: &dyn ChatModel,
    opts: &RequestOptions,
    gate: Option<&tokio::sync::Notify>,
) {
    let mut history = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text(
            "Call lookup exactly once with {}. Then respond with the returned code.".into(),
        )],
    }];
    for first in [true, false] {
        let (tx, mut rx) = mpsc::channel(16);
        let drive = async {
            adapter
                .complete(&history, &[tool()], opts, Some(tx))
                .await
                .unwrap()
        };
        let read = async {
            let mut events = vec![];
            while let Some(e) = rx.recv().await {
                events.push(e);
            }
            events
        };
        let (response, events) = tokio::join!(drive, read);
        if gate.is_some() {
            assert_eq!(
                (response.usage.input_tokens, response.usage.output_tokens),
                (7, 2)
            );
        }
        assert!(response.usage.input_tokens > 0 && response.usage.output_tokens > 0);
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, StreamEvent::Done { .. }))
                .count(),
            1
        );
        assert!(matches!(events.last(),Some(StreamEvent::Done{usage}) if usage==&response.usage));
        if first {
            if let Some(n) = gate {
                n.notified().await;
            }
            assert_eq!(response.stop_reason, StopReason::ToolUse);
            let id = response
                .content
                .iter()
                .find_map(|b| match b {
                    ContentBlock::ToolUse { id, name, .. } if name == "lookup" => Some(id.clone()),
                    _ => None,
                })
                .unwrap();
            assert!(events
                .iter()
                .any(|e| matches!(e,StreamEvent::ToolUseEnd{id:i} if i==&id)));
            history.push(Message {
                role: Role::Assistant,
                content: response.content,
            });
            history.push(Message {
                role: Role::User,
                content: vec![ContentBlock::ToolResult {
                    tool_use_id: id,
                    content: json!("ok"),
                }],
            });
        } else {
            assert_eq!(response.stop_reason, StopReason::EndTurn);
            assert!(events.iter().any(|e| matches!(e, StreamEvent::Text { .. })));
            assert!(response
                .content
                .iter()
                .any(|b| matches!(b,ContentBlock::Text(s) if s.to_lowercase().contains("ok"))));
        }
    }
}

#[tokio::test]
async fn all_protocols_pin_across_refresh_and_retry() {
    let chat = (Api::Chat, "chat-completions", "/openai/v1/chat/completions");
    let messages = (Api::Messages, "messages", "/anthropic/v1/messages");
    let responses = (Api::Responses, "responses", "/openai/v1/responses");
    for ((api, name, path), (next_api, preferred, next_path)) in
        [(chat, responses), (messages, chat), (responses, messages)]
    {
        let s = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let d = service(&s, "opencode-go", "go-key");
        let page = discover(&s, &d, name).await;
        let id = "chat/team/alpha";
        let plan = d
            .routes(Some(&page), id)
            .unwrap()
            .preflight(&requirements())
            .unwrap();
        assert_eq!(plan.route().api, api);
        let adapter = plan.bind(Some(("client/1", "session-a"))).unwrap();
        assert_eq!(adapter.provider_name(), "opencode-go");
        let opts = plan.options();
        let tools = [tool()];
        let ((headers, _), failed) = tokio::join!(
            exchange(&s, "go-key session-a", "429 Too Many Requests"),
            adapter.complete(&[], &tools, &opts, None)
        );
        let err = failed.unwrap_err();
        assert_eq!(err.status, Some(429));
        assert!(!format!("{err:?}").contains("go-key"));
        assert!(headers.starts_with(&format!("POST {path} ")));
        let gate = tokio::sync::Notify::new();
        let mut refreshed = None;
        let serve = async {
            for first in [true, false] {
                let (headers, body) = exchange(&s, &events(api, first), "200 OK").await;
                assert!(headers.starts_with(&format!("POST {path} ")));
                assert!(
                    headers.contains("user-agent: client/1")
                        && headers.contains("x-opencode-session: session-a")
                );
                if api == Api::Messages {
                    assert!(headers.contains("x-api-key: go-key"));
                } else {
                    assert!(headers.contains("authorization: Bearer go-key"));
                }
                assert_eq!(body["model"], id);
                assert_eq!(body["stream"], true);
                assert!(body["tools"].is_array());
                if first {
                    refreshed = Some(discover(&s, &d, preferred).await);
                    gate.notify_one();
                } else {
                    match api {
                        Api::Chat => {
                            assert_eq!(body["reasoning_effort"], "medium");
                            assert_eq!(body["messages"][1]["reasoning_content"], "trace");
                            assert_eq!(body["messages"][2]["tool_call_id"], "c1");
                        }
                        Api::Messages => {
                            assert_eq!(body["output_config"]["effort"], "medium");
                            assert_eq!(body["messages"][1]["content"][0]["signature"], "sig");
                            assert_eq!(body["messages"][2]["content"][0]["tool_use_id"], "c1");
                        }
                        Api::Responses => {
                            assert_eq!(body["reasoning"]["effort"], "medium");
                            assert_eq!(body["input"][1]["encrypted_content"], "opaque");
                            assert_eq!(body["input"][3]["call_id"], "c1");
                        }
                        _ => unreachable!(),
                    }
                }
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(serve, roundtrip(adapter.as_ref(), &opts, Some(&gate)))
        })
        .await
        .unwrap();

        // Only a newly bound run may use the refreshed recommendation.
        let updated = refreshed.expect("catalog refreshed between tool calls");
        let next = d
            .routes(Some(&updated), id)
            .unwrap()
            .preflight(&requirements())
            .unwrap();
        assert_eq!(next.route().api, next_api);
        let model = next.bind(Some(("client/1", "session-b"))).unwrap();
        let options = next.options();
        let reply = events(next_api, false);
        let input = [Message {
            role: Role::User,
            content: vec![ContentBlock::Text("Reply ok".into())],
        }];
        let ((headers, body), result) =
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                tokio::join!(
                    exchange(&s, &reply, "200 OK"),
                    model.complete(&input, &tools, &options, None)
                )
            })
            .await
            .expect("new run did not complete on the refreshed route");
        assert!(headers.starts_with(&format!("POST {next_path} ")));
        assert!(headers.contains("x-opencode-session: session-b"));
        assert_eq!(body["model"], id);
        assert_eq!(body["stream"], true);
        assert!(body["tools"].is_array());
        assert_eq!(result.unwrap().stop_reason, StopReason::EndTurn);
    }
}

#[tokio::test]
async fn shared_responses_isolates_deployments() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    for (provider, key, path) in [
        ("opencode-go", "go-key", "/openai/v1/responses"),
        ("openai", "direct-key", "/v1/responses"),
    ] {
        let d = service(&server, provider, key);
        let page = discover(&server, &d, "responses").await;
        let plan = d
            .routes(Some(&page), "gpt-6-luna")
            .unwrap()
            .preflight(&requirements())
            .unwrap();
        let go = provider == "opencode-go";
        let adapter = plan.bind(go.then_some(("test/1", "session-a"))).unwrap();
        let body = events(Api::Responses, false);
        let opts = plan.options();
        let ((headers, _), result) = tokio::join!(
            exchange(&server, &body, "200 OK"),
            adapter.complete(&[], &[], &opts, None)
        );
        assert_eq!(result.unwrap().usage.input_tokens, 7);
        assert!(headers.starts_with(&format!("POST {path} ")));
        assert!(headers.contains(&format!("authorization: Bearer {key}")));
        assert_eq!(headers.contains("session-a"), go);
        assert!(!headers.contains(if go { "direct-key" } else { "go-key" }));
    }
}

#[tokio::test]
#[ignore = "requires OPENCODE_API_KEY and bills two Go completions"]
async fn live_go_luna() {
    let d = Deployment::new("opencode-go", &std::env::var("OPENCODE_API_KEY").unwrap()).unwrap();
    let page = d.discovery().unwrap().next_page().await.unwrap().unwrap();
    let plan = d
        .routes(Some(&page), "gpt-6-luna")
        .unwrap()
        .preflight(&requirements())
        .unwrap();
    assert_eq!(plan.route().api, Api::Responses);
    let id = format!("orchest-acceptance-{}", std::process::id());
    let adapter = plan.bind(Some(("orchest-acceptance/0.3.0", &id))).unwrap();
    roundtrip(adapter.as_ref(), &plan.options(), None).await;
}

#[tokio::test]
#[ignore = "requires OPENAI_API_KEY and bills two OpenAI completions"]
async fn live_openai_luna() {
    let d = Deployment::new("openai", &std::env::var("OPENAI_API_KEY").unwrap()).unwrap();
    let plan = d
        .routes(None, "gpt-6-luna")
        .unwrap()
        .preflight(&requirements())
        .unwrap();
    assert_eq!(plan.route().api, Api::Responses);
    roundtrip(plan.bind(None).unwrap().as_ref(), &plan.options(), None).await;
}

#[tokio::test]
async fn pinned_go_effort_reaches_the_wire() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let go = service(&server, "opencode-go", "key");
    let page = discover(&server, &go, "unknown").await;
    let routes = go.routes(Some(&page), "gpt-6-luna").unwrap();
    for (effort, expected) in [
        (None, Some("medium")),
        (Some(ThinkingLevel::Off), None),
        (Some(ThinkingLevel::Disabled), Some("none")),
        (Some(ThinkingLevel::Max), Some("max")),
    ] {
        let plan = routes
            .preflight(&Requirements {
                effort,
                ..requirements()
            })
            .unwrap();
        let model = plan.bind(Some(("client/1", "session"))).unwrap();
        let mut opts = plan.options();
        opts.thinking = ThinkingLevel::High;
        assert!(model.complete(&[], &[tool()], &opts, None).await.is_err());
        let opts = plan.options();
        let response = events(Api::Responses, false);
        let tools = [tool()];
        let ((_, body), result) = tokio::join!(
            exchange(&server, &response, "200 OK"),
            model.complete(&[], &tools, &opts, None)
        );
        result.unwrap();
        assert_eq!(
            body.get("reasoning"),
            expected.map(|effort| json!({"effort":effort})).as_ref()
        );
    }
}
