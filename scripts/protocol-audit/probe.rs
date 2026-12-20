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
    let dep = Deployment::new("opencode-go", "dummy")
        .unwrap()
        .with_base_url(&base)
        .unwrap();
    let page = dep.discovery().unwrap().next_page().await.unwrap().unwrap();
    let plan = dep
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
    config.model.options = plan.options();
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
        Arc::from(plan.bind(Some(("audit/1", "session"))).unwrap()),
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
    handle.wait().await;
}
