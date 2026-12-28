use orchest::{
    events::RuntimeEvent,
    run::{AgentConfig, AgentRun, BackoffStrategy, RequestResponse, RetryPolicy, RunOutcome},
    tool::{
        mcp::{McpClient, McpHttpClient, McpTool},
        registry::ToolRegistry,
        Approval, Tool, ToolContext, ToolError, ToolMetadata, ToolOutput,
    },
};
use orchest_protocol::{CapabilitySource, ChatModel, RequestOptions, StopReason, ThinkingLevel};
use orchest_provider::routing::{bind_explicit, Api, Deployment, Requirements};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::AsyncWriteExt;

struct Probe(Value, ToolMetadata);
#[async_trait::async_trait]
impl Tool for Probe {
    fn name(&self) -> &str {
        "record_probe"
    }
    fn description(&self) -> &str {
        "record"
    }
    fn input_schema(&self) -> &Value {
        &self.0
    }
    fn output_schema(&self) -> Option<&Value> {
        None
    }
    fn metadata(&self) -> &ToolMetadata {
        &self.1
    }
    async fn execute(&self, input: Value, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let mut f = tokio::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open("journal")
            .await
            .unwrap();
        f.write_all(format!("{input}\n").as_bytes()).await.unwrap();
        f.flush().await.unwrap();
        Ok(ToolOutput::Immediate(json!("readback-42")))
    }
}

async fn select(base: &str, api: Api, case: &str) -> Option<(Box<dyn ChatModel>, RequestOptions)> {
    if case.starts_with("explicit_") {
        let root = format!("{base}/tenant/v1/");
        if case == "explicit_blocked" {
            let suffix = if api == Api::Responses {
                "responses"
            } else {
                "messages"
            };
            assert!(
                bind_explicit(api, &format!("{root}{suffix}"), "dummy", "team/fixture").is_err()
            );
            return None;
        }
        let adapter = bind_explicit(api, &root, "dummy", "team/fixture").unwrap();
        let caps = adapter.capabilities();
        assert_eq!(caps.source, CapabilitySource::Assumed);
        assert!(caps.tool_use && caps.streaming);
        return Some((
            adapter,
            RequestOptions {
                max_tokens: Some(128),
                ..Default::default()
            },
        ));
    }

    let dep = Deployment::new("opencode-go", "dummy")
        .unwrap()
        .with_base_url(base)
        .unwrap();
    let page = dep.discovery().unwrap().next_page().await.unwrap().unwrap();
    let auto = case.starts_with("route_");
    let id = if auto { "team/fixture" } else { "fixture" };
    let routes = dep.routes(Some(&page), id).unwrap();
    let req = Requirements {
        api: if auto { None } else { Some(api) },
        tools: true,
        max_tokens: auto.then_some(128),
        effort: Some(ThinkingLevel::Off),
        ..Default::default()
    };
    if auto {
        // An explicit incompatible recommendation must never silently fall back.
        let preferred = routes.recommended().unwrap();
        assert_ne!(preferred, api);
        assert!(routes
            .preflight(&Requirements {
                api: Some(preferred),
                ..req.clone()
            })
            .is_err());
        if case == "route_blocked" {
            assert!(routes.preflight(&req).is_err());
            return None;
        }
    }
    let plan = routes.preflight(&req).unwrap();
    assert_eq!(plan.route().api, api);
    let adapter = plan.bind(Some(("audit/1", "session"))).unwrap();
    if auto {
        let caps = adapter.capabilities();
        assert!(caps.tool_use && caps.streaming);
        assert_eq!(caps.max_output_tokens, Some(256));
        // A new list no longer permits this task. The bound adapter owns its snapshot.
        let newer = dep.discovery().unwrap().next_page().await.unwrap().unwrap();
        assert!(dep
            .routes(Some(&newer), id)
            .unwrap()
            .preflight(&req)
            .is_err());
    }
    Some((adapter, plan.options()))
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let a = std::env::args().collect::<Vec<_>>();
    let api = match a[1].as_str() {
        "chat" => Api::Chat,
        "msg" => Api::Messages,
        "resp" => Api::Responses,
        _ => panic!(),
    };
    let base = format!("http://127.0.0.1:{}", a[2].parse::<u16>().unwrap());
    let journey = a[4].starts_with("route_") || a[4].starts_with("explicit_");
    let Some((adapter, options)) = select(&base, api, &a[4]).await else {
        return;
    };
    let mut registry = ToolRegistry::new();
    if a[3] == "mcp" {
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
    } else {
        let schema =
            json!({"type":"object","properties":{"nonce":{"type":"string"}},"required":["nonce"]});
        let metadata = ToolMetadata {
            approval: Approval::Never,
            ..Default::default()
        };
        registry
            .register(Arc::new(Probe(schema, metadata)))
            .unwrap();
    }
    let mut config = AgentConfig::new("audit", Default::default());
    config.model.options = options;
    if journey && a[5] == "once" {
        config.retry_policy = Some(RetryPolicy {
            max_retries: 1,
            backoff: BackoffStrategy::Fixed(std::time::Duration::from_millis(1)),
        });
    }
    use orchest_protocol::{GenerationOptions, ToolChoice};
    let mut options = GenerationOptions::default();
    match a[4].as_str() {
        "choice_none" => options.tool_choice = Some(ToolChoice::None),
        "choice_required" => options.tool_choice = Some(ToolChoice::Required),
        "choice_named" => options.tool_choice = Some(ToolChoice::Named("record_probe".into())),
        "parallel_disabled" => options.parallel_tool_calls = Some(false),
        _ => {}
    }
    config.model.options.generation = Some(Box::new(options));
    let (handle, mut rx) = AgentRun::start(
        config,
        "record test-value".into(),
        Arc::from(adapter),
        registry,
    );
    while let Some(e) = rx.recv().await {
        println!("{}", json!(e));
        if let RuntimeEvent::ApprovalRequested { request_id, .. } = e {
            handle
                .respond(&request_id, RequestResponse::approve())
                .await
                .unwrap();
        }
    }
    if journey {
        let accepted = match handle.outcome().unwrap() {
            RunOutcome::Completed {
                output,
                stop_reason: StopReason::EndTurn,
            } if output == "done" => true,
            RunOutcome::Failed { .. } => false,
            other => panic!("unexpected root result {other:?}"),
        };
        println!("{}", json!({"accepted":accepted}));
    }
    handle.wait().await;
}
