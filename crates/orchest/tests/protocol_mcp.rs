//! Real AgentRun with a local counter or an approval-gated loopback MCP tool.
use orchest::{
    events::RuntimeEvent,
    run::{AgentConfig, AgentRun, RequestResponse},
    tool::{
        mcp::{McpClient, McpHttpClient, McpTool},
        registry::ToolRegistry,
        Approval, Tool, ToolContext, ToolError, ToolMetadata, ToolOutput,
    },
};
use orchest_protocol::ThinkingLevel;
use orchest_provider::routing::{Api, Deployment, Requirements};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

struct LocalProbe {
    calls: AtomicUsize,
    schema: Value,
    metadata: ToolMetadata,
}

#[async_trait::async_trait]
impl Tool for LocalProbe {
    fn name(&self) -> &str {
        "lookup"
    }
    fn description(&self) -> &str {
        "lookup"
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn output_schema(&self) -> Option<&Value> {
        None
    }
    fn metadata(&self) -> &ToolMetadata {
        &self.metadata
    }
    async fn execute(&self, _: Value, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(ToolOutput::Immediate(json!("evidence-42")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Case {
    Valid,
    Cut,
    Conflict,
    ReverseConflict,
    LateCall,
    RefusalDelta,
    RefusalPart,
    RefusalItem,
    IncompleteStart,
    RefusalDone,
    IncompleteItem,
    IncompleteSnapshot,
    InProgressSnapshot,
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
fn events(api: Api, call: bool, case: Case) -> String {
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
            if call && matches!(case, Case::Conflict | Case::ReverseConflict) {
                let index = if case == Case::Conflict { 1 } else { 2 };
                v.insert(
                    index,
                    json!({"choices":[{"delta":{},"finish_reason":"length"}]}),
                );
            }
            if call && case == Case::LateCall {
                v.swap(0, 1);
            }
            v.push(json!({"choices":[],"usage":{"prompt_tokens":7,"completion_tokens":2}}));
            frames(v) + "data: [DONE]\n\n"
        }
        Api::Responses => {
            let item =
                json!({"type":"function_call","call_id":"c1","name":"lookup","arguments":"{}"});
            let (mut v, mut output) = if call {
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
            if call {
                v[0]["item"]["status"] = json!("in_progress");
                v[2]["item"]["status"] = json!("completed");
                output[0]["status"] = json!("completed");
                match case {
                    Case::RefusalDelta => v.insert(
                        0,
                        json!({
                            "type":"response.refusal.delta", "output_index":1, "delta":"refused"
                        }),
                    ),
                    Case::RefusalDone => v.push(json!({
                        "type":"response.refusal.done", "output_index":1, "refusal":"refused"
                    })),
                    Case::RefusalPart => v.push(json!({
                        "type":"response.content_part.done", "output_index":1,
                        "part":{"type":"refusal","refusal":"refused"}
                    })),
                    Case::RefusalItem => v.push(json!({
                        "type":"response.output_item.done", "output_index":1,
                        "item":{"type":"message","content":[{"type":"refusal","refusal":"refused"}]}
                    })),
                    Case::IncompleteStart => v[0]["item"]["status"] = json!("incomplete"),
                    Case::IncompleteItem => v[2]["item"]["status"] = json!("incomplete"),
                    Case::IncompleteSnapshot => output[0]["status"] = json!("incomplete"),
                    Case::InProgressSnapshot => output[0]["status"] = json!("in_progress"),
                    _ => {}
                }
            }
            v.push(json!({"type":"response.completed","response":{"status":"completed","output":output,"usage":{"input_tokens":7,"output_tokens":2}}}));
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
            if call && matches!(case, Case::Conflict | Case::ReverseConflict) {
                let offset = if case == Case::Conflict { 2 } else { 1 };
                v.insert(
                    v.len() - offset,
                    json!({"type":"message_delta","delta":{"stop_reason":"refusal"}}),
                );
            }
            if call && case == Case::LateCall {
                let stop = v.remove(v.len() - 2);
                v.insert(1, stop);
            }
            frames(v)
        }
        _ => unreachable!(),
    }
}

async fn drive(base: &str, api: Api, valid: bool, local: Option<Arc<LocalProbe>>) {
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
    let mut registry = ToolRegistry::new();
    let mcp = local.is_none();
    if let Some(tool) = local {
        registry.register(tool).unwrap();
    } else {
        let client = Arc::new(
            McpHttpClient::connect(&format!("{base}/mcp"), None)
                .await
                .unwrap(),
        );
        let def = client.list_tools().await.unwrap().pop().unwrap();

        registry
            .register(Arc::new(McpTool::new(
                "local".into(),
                def,
                McpClient::Http(client),
            )))
            .unwrap();
    }
    let mut config = AgentConfig::new("test", Default::default());
    config.model.options = plan.options();
    let (handle, mut rx) = AgentRun::start(
        config,
        "lookup".into(),
        Arc::from(plan.bind(Some(("fixture/1", "session"))).unwrap()),
        registry,
    );
    let mut approvals = 0;
    let mut dispatched = 0;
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
            RuntimeEvent::ToolDispatched { .. } => dispatched += 1,
            RuntimeEvent::RunCompleted { .. } => terminal = Some(true),
            RuntimeEvent::RunFailed { error, .. } => {
                assert!(!valid, "{error:?}");
                terminal = Some(false);
            }
            _ => {}
        }
    }
    handle.wait().await;
    assert_eq!(approvals, usize::from(valid && mcp));
    assert_eq!(dispatched, usize::from(valid));
    assert_eq!(terminal, Some(valid));
}

async fn scenario(api: Api, case: Case, mcp: bool) {
    let valid = case == Case::Valid;
    let probe = Arc::new(LocalProbe {
        calls: AtomicUsize::new(0),
        schema: json!({"type":"object"}),
        metadata: ToolMetadata {
            approval: Approval::Never,
            ..Default::default()
        },
    });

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
                let mut stream = events(api, turns == 1, case);
                if case == Case::Cut {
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
    tokio::select! {_ = server=>unreachable!(), _=drive(&base,api,valid,(!mcp).then(||probe.clone()))=>{}}
    assert_eq!(calls, usize::from(valid && mcp));
    assert_eq!(
        probe.calls.load(Ordering::SeqCst),
        usize::from(valid && !mcp)
    );
    assert_eq!(turns, if valid { 2 } else { 1 });
}

async fn check(api: Api, case: Case) {
    for mcp in [false, true] {
        tokio::time::timeout(Duration::from_secs(8), scenario(api, case, mcp))
            .await
            .unwrap_or_else(|_| panic!("{api:?} {case:?} mcp={mcp} timed out"));
    }
}

#[tokio::test]
async fn only_complete_streams_reach_tools() {
    for api in [Api::Chat, Api::Responses, Api::Messages] {
        check(api, Case::Valid).await;
        check(api, Case::Cut).await;
    }
}

#[tokio::test]
async fn chat_conflicts_never_dispatch() {
    check(Api::Chat, Case::Conflict).await;
    check(Api::Chat, Case::ReverseConflict).await;
    check(Api::Chat, Case::LateCall).await;
}

#[tokio::test]
async fn messages_conflicts_never_dispatch() {
    check(Api::Messages, Case::Conflict).await;
    check(Api::Messages, Case::ReverseConflict).await;
    check(Api::Messages, Case::LateCall).await;
}

#[tokio::test]
async fn responses_refusal_never_dispatches() {
    check(Api::Responses, Case::RefusalDelta).await;
    check(Api::Responses, Case::RefusalDone).await;
    check(Api::Responses, Case::RefusalPart).await;
    check(Api::Responses, Case::RefusalItem).await;
}

#[tokio::test]
async fn responses_unfinished_items_never_dispatch() {
    for case in [
        Case::IncompleteStart,
        Case::IncompleteItem,
        Case::IncompleteSnapshot,
        Case::InProgressSnapshot,
    ] {
        check(Api::Responses, case).await;
    }
}
