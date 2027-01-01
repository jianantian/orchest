//! Public SDK fixtures, independent of any paid model or model name.
use super::*;
use orchest_protocol::{GenerationOptions, OutputSchema, ToolChoice};
use std::time::Duration;

const ALL: [Api; 3] = [Api::Chat, Api::Responses, Api::Messages];

async fn bound(
    s: &TcpListener,
    api: Api,
    level: ThinkingLevel,
) -> (Box<dyn ChatModel>, RequestOptions) {
    let deployment = service(s, "opencode-go", "local-key");
    let page = discover(s, &deployment, "unknown").await;
    let plan = deployment
        .routes(Some(&page), "chat/team/alpha")
        .unwrap()
        .preflight(&Requirements {
            api: Some(api),
            tools: true,
            effort: Some(level),
            ..Default::default()
        })
        .unwrap();
    (
        plan.bind(Some(("fixture/1", "session"))).unwrap(),
        plan.options(),
    )
}

async fn request(
    s: &TcpListener,
    model: &dyn ChatModel,
    opts: &RequestOptions,
    events: &str,
    history: &[Message],
) -> (
    Value,
    Result<orchest_protocol::ModelResponse, orchest_protocol::ModelError>,
) {
    let tools = [tool()];
    tokio::time::timeout(Duration::from_secs(5), async {
        let ((_, body), result) = tokio::join!(
            exchange(s, events, "200 OK"),
            model.complete(history, &tools, opts, None)
        );
        (body, result)
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn explicit_controls_reach_the_correct_wire_fields() {
    let s = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let schema = json!({"type":"object","properties":{},"additionalProperties":false});
    for api in ALL {
        let (model, mut opts) = bound(&s, api, ThinkingLevel::Off).await;
        opts.generation = Some(Box::new(GenerationOptions {
            tool_choice: Some(ToolChoice::Named("lookup".into())),
            parallel_tool_calls: Some(false),
            strict_tools: Some(true),
            output_schema: Some(OutputSchema {
                name: "answer".into(),
                schema: schema.clone(),
            }),
            ..Default::default()
        }));
        let (body, result) = request(&s, model.as_ref(), &opts, &events(api, false), &[]).await;
        result.unwrap();
        match api {
            Api::Chat => {
                assert_eq!(
                    body["response_format"],
                    json!({"type":"json_schema","json_schema":{"name":"answer","strict":true,"schema":schema}})
                );
                assert_eq!(
                    body["tool_choice"],
                    json!({"type":"function","function":{"name":"lookup"}})
                );
                assert_eq!(body["tools"][0]["function"]["strict"], true);
                assert_eq!(body["parallel_tool_calls"], false);
            }
            Api::Responses => {
                assert_eq!(
                    body["text"]["format"],
                    json!({"type":"json_schema","name":"answer","schema":schema,"strict":true})
                );
                assert_eq!(
                    body["tool_choice"],
                    json!({"type":"function","name":"lookup"})
                );
                assert_eq!(body["tools"][0]["strict"], true);
                assert_eq!(body["parallel_tool_calls"], false);
            }
            Api::Messages => {
                assert_eq!(
                    body["output_config"]["format"],
                    json!({"type":"json_schema","schema":schema})
                );
                assert_eq!(
                    body["tool_choice"],
                    json!({"type":"tool","name":"lookup","disable_parallel_tool_use":true})
                );
                assert_eq!(body["tools"][0]["strict"], true);
                assert!(body.get("parallel_tool_calls").is_none());
                let (thinking, mut active) = bound(&s, api, ThinkingLevel::Medium).await;
                active.generation = opts.generation.clone();
                let err = tokio::time::timeout(
                    Duration::from_secs(1),
                    thinking.complete(&[], &[tool()], &active, None),
                )
                .await
                .unwrap()
                .unwrap_err();
                assert_eq!(err.code.as_deref(), Some("unsupported_option"));
                active.generation.as_mut().unwrap().tool_choice = Some(ToolChoice::Auto);
                let (body, result) =
                    request(&s, thinking.as_ref(), &active, &events(api, false), &[]).await;
                result.unwrap();
                assert_eq!(body["output_config"]["effort"], "medium");
                assert_eq!(body["output_config"]["format"]["schema"], schema);
            }
            _ => unreachable!(),
        }
        opts.generation.as_mut().unwrap().tool_choice = Some(ToolChoice::Named("absent".into()));
        let err = tokio::time::timeout(
            Duration::from_secs(1),
            model.complete(&[], &[tool()], &opts, None),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code.as_deref(), Some("unsupported_option"));
    }
}

#[tokio::test]
async fn errors_survive_binding_without_disclosing_payloads() {
    let s = TcpListener::bind("127.0.0.1:0").await.unwrap();
    for (api, event, code) in [
        (
            Api::Chat,
            json!({"error":{"message":"secret"}}),
            "upstream_stream_error",
        ),
        (
            Api::Messages,
            json!({"type":"error","error":{"type":"overloaded_error","message":"secret"}}),
            "upstream_stream_error",
        ),
        (
            Api::Responses,
            json!({"type":"response.incomplete","response":{"incomplete_details":{"reason":"max_output_tokens"}}}),
            "max_output_tokens",
        ),
        (
            Api::Responses,
            json!({"type":"response.failed","response":{"error":{"message":"secret"}}}),
            "response_failed",
        ),
    ] {
        let (model, opts) = bound(&s, api, ThinkingLevel::Medium).await;
        let (_, result) = request(&s, model.as_ref(), &opts, &frames(vec![event]), &[]).await;
        let err = result.unwrap_err();
        assert_eq!(err.code.as_deref(), Some(code));
        if api == Api::Messages {
            assert_eq!(err.status, Some(529));
        }
        assert!(!format!("{err:?}").contains("secret"));
    }
}

#[tokio::test]
async fn native_preserves_multimodal_json_and_unknown_events() {
    let s = TcpListener::bind("127.0.0.1:0").await.unwrap();
    for (provider, api, path, mut body, terminal) in [
        (
            "openai",
            Api::Chat,
            "/v1/chat/completions",
            json!({"messages":[{"role":"developer","content":"help"}],"modalities":["text","audio"],"audio":{"format":"wav","voice":"alloy"}}),
            "data: [DONE]\n\n",
        ),
        (
            "openai",
            Api::Responses,
            "/v1/responses",
            json!({"previous_response_id":"r1","input":[{"role":"user","content":[{"type":"input_file","file_id":"f"}]}]}),
            "data: {\"type\":\"response.completed\",\"response\":{}}\n\n",
        ),
        (
            "anthropic",
            Api::Messages,
            "/v1/messages",
            json!({"max_tokens":100,"messages":[{"role":"user","content":[{"type":"document","source":{"type":"text","media_type":"text/plain","data":"hi"}}]}]}),
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        ),
    ] {
        let d = service(&s, provider, "local-key");
        let client = d.native(api, None).unwrap();
        let client = if api == Api::Messages {
            client.with_anthropic_beta("fixture-beta").unwrap()
        } else {
            client
        };
        body["model"] = json!("opaque/demo");
        let response = json!({"id":"synthetic","extension":{"foo":"你💡"}});
        let json = response.to_string();
        let ((headers, actual), result) =
            tokio::join!(exchange(&s, &json, "200 OK"), client.complete(body.clone()));
        assert_eq!(result.unwrap(), response);
        assert!(headers.starts_with(&format!("POST {path} ")));
        if api == Api::Messages {
            assert!(
                headers.contains("anthropic-beta: fixture-beta")
                    && headers.contains("x-api-key: local-key")
            );
        } else {
            assert!(headers.contains("authorization: Bearer local-key"));
        }
        body["stream"] = json!(false);
        assert_eq!(actual, body);
        body["stream"] = json!(true);
        let events = format!(": ping\r\nevent: future\r\ndata: {json}\r\n\r\n{terminal}");
        let (tx, mut rx) = mpsc::channel(4);
        let ((_, actual), result) = tokio::join!(
            exchange(&s, &events, "200 OK"),
            client.stream(body.clone(), tx)
        );
        result.unwrap();
        assert_eq!(actual, body);
        let event = rx.recv().await.unwrap();
        assert_eq!(event.event.as_deref(), Some("future"));
        assert_eq!(event.data, response);
        assert_eq!(rx.recv().await.is_some(), api != Api::Chat);
        assert!(rx.recv().await.is_none());
        let (tx, _rx) = mpsc::channel(1);
        let ((_, _), result) = tokio::join!(
            exchange(&s, "data: {}\n\n", "200 OK"),
            client.stream(body, tx)
        );
        assert_eq!(
            result.unwrap_err().code.as_deref(),
            Some("stream_interrupted")
        );
    }
}

fn two_calls(api: Api) -> String {
    let mut v: Vec<Value> = events(api, true)
        .lines()
        .filter_map(|l| serde_json::from_str(l.strip_prefix("data: ")?).ok())
        .collect();
    match api {
        Api::Chat => {
            let mut second = v[1]["choices"][0]["delta"]["tool_calls"][0].clone();
            second["id"] = json!("c2");
            second["index"] = json!(1);
            second["function"]["arguments"] = json!("{");
            v[1]["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"] = json!("{");
            v[1]["choices"][0]["delta"]["tool_calls"]
                .as_array_mut()
                .unwrap()
                .push(second);
            v.insert(2,json!({"choices":[{"delta":{"tool_calls":[{"index":1,"function":{"arguments":"}"}},{"index":0,"function":{"arguments":"}"}}]}}]}));
            return frames(v) + "data: [DONE]\n\n";
        }
        Api::Responses => {
            let mut second = v[..3].to_vec();
            for e in &mut second {
                e["output_index"] = json!(2);
                if e.get("item").is_some() {
                    e["item"]["call_id"] = json!("c2");
                }
            }
            v[3]["response"]["output"]
                .as_array_mut()
                .unwrap()
                .push(second[2]["item"].clone());
            v.insert(1, second.remove(0));
            v.splice(3..3, second);
        }
        Api::Messages => {
            let mut second = v[6..9].to_vec();
            second[0]["content_block"]["id"] = json!("c2");
            v.splice(9..9, second);
        }
        _ => unreachable!(),
    }
    frames(v)
}

#[tokio::test]
async fn multiple_calls_keep_ids_when_results_arrive_in_reverse() {
    let s = TcpListener::bind("127.0.0.1:0").await.unwrap();
    for api in ALL {
        let (model, opts) = bound(&s, api, ThinkingLevel::Medium).await;
        let (_, result) = request(&s, model.as_ref(), &opts, &two_calls(api), &[]).await;
        let response = result.unwrap();
        assert_eq!(response.stop_reason, StopReason::ToolUse);
        assert_eq!(
            response
                .content
                .iter()
                .filter(|b| matches!(b, ContentBlock::ToolUse { .. }))
                .count(),
            2
        );
        let history = [
            Message {
                role: Role::Assistant,
                content: response.content,
            },
            Message {
                role: Role::User,
                content: ["c2", "c1"]
                    .map(|id| ContentBlock::ToolResult {
                        tool_use_id: id.into(),
                        content: json!(format!("result-{id}")),
                    })
                    .into(),
            },
        ];
        let (body, result) =
            request(&s, model.as_ref(), &opts, &events(api, false), &history).await;
        assert_eq!(result.unwrap().usage.output_tokens, 2);
        let (rows, key, value) = match api {
            Api::Chat => (&body["messages"], "tool_call_id", "content"),
            Api::Responses => (&body["input"], "call_id", "output"),
            Api::Messages => (
                &body["messages"].as_array().unwrap().last().unwrap()["content"],
                "tool_use_id",
                "content",
            ),
            _ => unreachable!(),
        };
        for id in ["c1", "c2"] {
            assert!(rows.as_array().unwrap().iter().any(|r|r[key]==id && r[value].to_string().contains(&format!("result-{id}"))),"{rows}");
        }
    }
}

#[tokio::test]
async fn elss_effort_preserves_signed_tool_roundtrip_and_explicit_controls() {
    let s = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model =
        orchest_provider::create_adapter_from_config(orchest_provider::ProviderRuntimeConfig {
            model: "elss/messages/private/opaque-id".into(),
            api_key: Some("test-key".into()),
            api_key_env: None,
            api_url: Some(format!("http://{}", s.local_addr().unwrap())),
            max_tokens: Some(1024),
        })
        .unwrap();
    let mut opts = RequestOptions::default();
    let mut history = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text("lookup".into())],
    }];
    let (first, reply) = request(
        &s,
        model.as_ref(),
        &opts,
        &events(Api::Messages, true),
        &history,
    )
    .await;
    let reply = reply.unwrap();
    assert_eq!(reply.stop_reason, StopReason::ToolUse);
    history.push(Message {
        role: Role::Assistant,
        content: reply.content,
    });
    history.push(Message {
        role: Role::User,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: "c1".into(),
            content: json!("evidence"),
        }],
    });
    let done = events(Api::Messages, false);
    let (second, reply) = request(&s, model.as_ref(), &opts, &done, &history).await;
    assert_eq!(reply.unwrap().stop_reason, StopReason::EndTurn);
    for body in [&first, &second] {
        assert_eq!(body["model"], "private/opaque-id");
        assert_eq!(body["max_tokens"], 1024);
        assert_eq!(
            body["thinking"],
            json!({"type":"adaptive","display":"summarized"})
        );
        assert_eq!(body["output_config"]["effort"], "medium");
    }
    let msgs = &second["messages"];
    assert_eq!(
        msgs[1]["content"][0],
        json!({"type":"thinking","thinking":"trace","signature":"sig"})
    );
    assert_eq!(msgs[1]["content"][1]["id"], "c1");
    assert_eq!(msgs[2]["content"][0]["tool_use_id"], "c1");
    assert_eq!(msgs[2]["content"][0]["content"], "evidence");

    opts.thinking_budget_tokens = Some(2048);
    opts.max_tokens = Some(4096);
    opts.compatibility_policy = orchest_protocol::CompatibilityPolicy::Strict;
    let (manual, reply) = request(&s, model.as_ref(), &opts, &done, &history).await;
    reply.unwrap();
    assert_eq!(manual["thinking"]["type"], "enabled");
    assert_eq!(manual["thinking"]["budget_tokens"], 2048);
    assert!(manual.get("output_config").is_none());
    opts.thinking = ThinkingLevel::Off;
    let (off, reply) = request(&s, model.as_ref(), &opts, &done, &history).await;
    reply.unwrap();
    assert_eq!(off["thinking"], json!({"type":"disabled"}));
    assert!(off.get("output_config").is_none());
}

#[tokio::test]
async fn native_stream_does_not_hide_errors_behind_terminal_labels() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    for (provider, api, events) in [
        ("openai", Api::Chat, "event: error\ndata: [DONE]\n\n"),
        (
            "openai",
            Api::Responses,
            "event: response.completed\ndata: {\"type\":\"response.failed\"}\n\n",
        ),
        (
            "openai",
            Api::Responses,
            "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"incomplete\"}}\n\n",
        ),
        (
            "anthropic",
            Api::Messages,
            "event: message_stop\ndata: {\"type\":\"error\"}\n\n",
        ),
    ] {
        let client = service(&server, provider, "test")
            .native(api, None)
            .unwrap();
        let (tx, _rx) = mpsc::channel(4);
        let (_, result) = tokio::join!(
            exchange(&server, events, "200 OK"),
            client.stream(json!({"model":"fixture"}), tx)
        );
        assert!(result.is_err(), "{events}");
    }
}
