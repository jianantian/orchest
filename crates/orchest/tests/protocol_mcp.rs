//! A real AgentRun, with independent loopback generation and MCP endpoints.
use orchest::{
    events::RuntimeEvent,
    run::{AgentConfig, AgentRun, RequestResponse},
    tool::{
        mcp::{McpClient, McpHttpClient, McpTool},
        registry::ToolRegistry,
    },
};
use orchest_protocol::ThinkingLevel;
use orchest_provider::routing::{Api, Deployment, Requirements};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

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
                        json!({"type":"response.output_item.added","output_index":0,"item":item}),
                        json!({"type":"response.function_call_arguments.delta","output_index":0,"delta":"{}"}),
                        json!({"type":"response.output_item.done","output_index":0,"item":item}),
                    ],
                    json!([item]),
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

async fn drive(base: &str, api: Api, cut: bool) {
    let deployment = Deployment::new("opencode-go", "local-key")
        .unwrap()
        .with_base_url(base)
        .unwrap();
    let page = deployment
        .discovery()
        .unwrap()
        .next_page()
        .await
        .unwrap()
        .unwrap();
    let plan = deployment
        .routes(Some(&page), "fixture")
        .unwrap()
        .preflight(&Requirements {
            api: Some(api),
            tools: true,
            effort: Some(ThinkingLevel::Off),
            ..Default::default()
        })
        .unwrap();
    let client = Arc::new(
        McpHttpClient::connect(&format!("{base}/mcp"), None)
            .await
            .unwrap(),
    );
    let def = client.list_tools().await.unwrap().pop().unwrap();
    let mut registry = ToolRegistry::new();
    registry
        .register(Arc::new(McpTool::new(
            "local".into(),
            def,
            McpClient::Http(client),
        )))
        .unwrap();
    let mut config = AgentConfig::new("test", Default::default());
    config.model.options = plan.options();
    let (handle, mut rx) = AgentRun::start(
        config,
        "lookup".into(),
        Arc::from(plan.bind(Some(("fixture/1", "session"))).unwrap()),
        registry,
    );
    let mut approvals = 0;
    let mut terminal = None;
    while let Some(event) = rx.recv().await {
        match event {
            RuntimeEvent::ApprovalRequested { request_id, .. } => {
                approvals += 1;
                handle
                    .respond(&request_id, RequestResponse::approve())
                    .await
                    .unwrap();
            }
            RuntimeEvent::RunCompleted { .. } => terminal = Some(true),
            RuntimeEvent::RunFailed { error, .. } => {
                assert!(cut, "{error:?}");
                terminal = Some(false);
            }
            _ => {}
        }
    }
    handle.wait().await;
    assert_eq!(terminal, Some(!cut));
    assert_eq!(approvals, usize::from(!cut));
}

async fn scenario(api: Api, cut: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let mut calls = 0;
    let mut turns = 0;
    let server = async {
        loop {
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
            let mut mime = "application/json";
            let body = if headers.starts_with("GET /v1/models ") {
                json!({"data":[{"id":"fixture","capabilities":{"tools":{"supported":true}},"api":{"responses":{},"messages":{},"chat-completions":{}}}]}).to_string()
            } else if headers.starts_with("POST /mcp ") {
                let rpc: Value = serde_json::from_slice(&data).unwrap();
                let result = match rpc["method"].as_str().unwrap() {
                    "initialize" => json!({}),
                    "tools/list" => {
                        json!({"tools":[{"name":"lookup","description":"lookup","inputSchema":{"type":"object"}}]})
                    }
                    "tools/call" => {
                        calls += 1;
                        assert!(!cut);
                        assert_eq!(rpc["params"], json!({"name":"lookup","arguments":{}}));
                        json!({"content":[{"type":"text","text":"evidence-42"}]})
                    }
                    _ => unreachable!(),
                };
                json!({"jsonrpc":"2.0","id":rpc["id"],"result":result}).to_string()
            } else {
                mime = "text/event-stream";
                turns += 1;
                let request = String::from_utf8(data).unwrap();
                assert!(request.contains("lookup"));
                if turns == 2 {
                    assert!(
                        request.contains("c1") && request.contains("evidence-42"),
                        "{request}"
                    );
                }
                let mut stream = events(api, turns == 1);
                if cut {
                    let last = stream.trim_end().rfind("\n\n").unwrap();
                    stream.truncate(last + 2);
                }
                stream
            };
            let response=format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: {mime}\r\n\r\n{body}",body.len());
            reader
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        }
    };
    tokio::select! {_ = server=>unreachable!(), _=drive(&base,api,cut)=>{}}
    assert_eq!(calls, usize::from(!cut));
    assert_eq!(turns, if cut { 1 } else { 2 });
}

#[tokio::test]
async fn only_complete_streams_reach_mcp() {
    for api in [Api::Chat, Api::Responses, Api::Messages] {
        for cut in [false, true] {
            tokio::time::timeout(Duration::from_secs(8), scenario(api, cut))
                .await
                .unwrap_or_else(|_| panic!("{api:?} cut={cut} timed out"));
        }
    }
}
