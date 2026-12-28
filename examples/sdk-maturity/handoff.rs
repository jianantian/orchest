//! Isolated public SDK consumer. Only handoff.py supplies the disposable working directory.
use async_trait::async_trait;
use orchest::{
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, StopReason, StreamEvent, TokenUsage,
    },
    run::{
        context::{ContextConfig, CurrentValue, Resource},
        AgentConfig, AgentRun, RunOutcome,
    },
    session::{
        input::{request, Command},
        inspection::{inspect_session, CallState},
        results::{read_results, ResultOutcome, ResultQuery},
        SqliteSessionStore as Store,
    },
    tool::{
        registry::ToolRegistry, Approval, JsonSchema, Tool, ToolContext, ToolDef, ToolError,
        ToolMetadata, ToolOutput,
    },
    trajectory::{Disclosure, Trajectory},
};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc;

const SOURCE: &str = "planning";
const DB: &str = "planning.sqlite";

struct Operation(&'static str, ToolMetadata);

#[async_trait]
impl Tool for Operation {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> &str {
        "Local fixture"
    }
    fn input_schema(&self) -> &JsonSchema {
        &Value::Null
    }
    fn output_schema(&self) -> Option<&JsonSchema> {
        None
    }
    fn metadata(&self) -> &ToolMetadata {
        &self.1
    }
    async fn execute(&self, _: Value, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        if self.0 == "send" {
            // A local receipt exists outside the SDK. Exit before returning to the runtime.
            let mut out = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("effects")
                .unwrap();
            writeln!(out, "notice-A").unwrap();
            out.sync_all().unwrap();
            std::process::exit(73);
        }
        // The producer can also keep the same approved fact in its own store.
        fs::write("retained", "slot-0900").unwrap();
        Ok(ToolOutput::Immediate(json!({"slot":"slot-0900"})))
    }
}

struct Fixture {
    tool: Option<&'static str>,
    answer: String,
    requests: Mutex<Vec<String>>,
}

#[async_trait]
impl ModelAdapter for Fixture {
    fn provider_name(&self) -> &str {
        "fixture"
    }
    fn model_name(&self) -> &str {
        "fixture"
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    async fn complete(
        &self,
        messages: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let input = serde_json::to_string(messages).unwrap();
        let mut seen = self.requests.lock().unwrap();
        seen.push(input.clone());
        let (block, stop_reason) = if let Some(name) = self.tool.filter(|_| seen.len() == 1) {
            (
                ContentBlock::ToolUse {
                    id: name.into(),
                    name: name.into(),
                    input: json!({"key":"private-argument"}),
                },
                StopReason::ToolUse,
            )
        } else {
            let text = if self.tool.is_some() {
                assert!(input.contains("slot-0900"));
                self.answer.clone()
            } else {
                // Derive the draft solely from what reached this model.
                assert!(!input.contains("private-"));
                let slots: Vec<_> = ["slot-0900", "slot-1100"]
                    .into_iter()
                    .filter(|slot| input.contains(slot))
                    .collect();
                assert_eq!(slots.len(), 1);
                assert_eq!(input.matches(slots[0]).count(), 1);
                format!("notice-A {}", slots[0])
            };
            (ContentBlock::Text(text), StopReason::EndTurn)
        };
        Ok(ModelResponse {
            content: vec![block],
            usage: TokenUsage::default(),
            stop_reason,
            option_adjustments: vec![],
        })
    }
}

fn config(store: Arc<Store>, id: &str) -> AgentConfig {
    AgentConfig::builder("notice", "fixture/fixture")
        .max_steps(4)
        .session_store(store, id)
        .build()
        .unwrap()
}

async fn produce(phase: &str) {
    let store = Arc::new(Store::open(DB).unwrap());
    let name = if phase == "interrupt" {
        "send"
    } else {
        "schedule"
    };
    let model = Arc::new(Fixture {
        tool: Some(name),
        answer: if phase == "full" {
            "notice-A slot-0900"
        } else {
            "notice-A"
        }
        .into(),
        requests: Mutex::default(),
    });
    let mut tools = ToolRegistry::new();
    tools
        .register(Arc::new(Operation(
            name,
            ToolMetadata {
                approval: Approval::Never,
                ..Default::default()
            },
        )))
        .unwrap();
    let mut cfg = config(store.clone(), SOURCE);
    let (h, mut events) = if phase == "interrupt" {
        cfg.resume_condition = inspect_session(&*store, SOURCE).await.unwrap().observation;
        AgentRun::resume_with_input(cfg, "send".into(), model.clone(), tools)
            .await
            .unwrap()
    } else {
        AgentRun::start(cfg, "private-planning".into(), model.clone(), tools)
    };
    while events.recv().await.is_some() {}
    assert!(matches!(
        h.outcome(),
        Ok(RunOutcome::Completed {
            stop_reason: StopReason::EndTurn,
            ..
        })
    ));
    h.wait().await;
    assert_eq!(model.requests.lock().unwrap().len(), 2);
    let address = request(&*store, SOURCE, None, Command::Inspect)
        .await
        .unwrap()
        .address;
    let page = read_results(&*store, &ResultQuery::new(address.clone()))
        .await
        .unwrap();
    assert_eq!(page.results.len(), 1);
    let report = inspect_session(&*store, SOURCE).await.unwrap();
    assert_eq!(report.calls.len(), 1);
    let call = &report.calls[0];
    assert_eq!(call.start_seq, page.results[0].start_seq);
    let seq = call.result_seq.unwrap();
    let mut allow = Disclosure::default();
    for id in ["hidden", "window"] {
        if id == "window" {
            allow.tools.insert("schedule".into());
            allow.outputs.insert(seq);
        }
        let doc = Trajectory::committed(id, &*store, &address, page.through, &allow)
            .await
            .unwrap();
        assert!(!doc.as_jsonl().contains("private-"));
        assert_eq!(doc.as_jsonl().contains("slot-0900"), id == "window");
        doc.archive(".").await.unwrap();
    }
    println!(
        "{}",
        json!({"address":address,"through":page.through,
        "terminal":page.results[0].seq,"result":seq})
    );
}

// Read the live source, including anything that happened after the archived cut.
async fn inspect(binding: Value) {
    let store = Store::open_reader(DB.into()).await.unwrap();
    let query = ResultQuery::new(serde_json::from_value(binding["address"].clone()).unwrap());
    let page = read_results(&store, &query).await.unwrap();
    let report = inspect_session(&store, SOURCE).await.unwrap();
    let observed = report.observation.as_ref().unwrap();
    assert_eq!(observed.scope, page.address.scope);
    assert_eq!(observed.instance, page.address.instance);
    assert_eq!(observed.session_id, page.address.session_id);
    assert_eq!(report.observed_seq, page.through);
    let last = page.results.last().unwrap();
    assert_eq!(last.seq, binding["terminal"]);
    if report
        .calls
        .iter()
        .any(|c| c.state == CallState::Dispatched)
    {
        println!("{}", json!({"status":"reconcile"}));
        return;
    }
    assert_eq!(page.through, binding["through"]);
    let ResultOutcome::Completed {
        output,
        stop_reason: StopReason::EndTurn,
    } = &last.outcome
    else {
        panic!("incomplete source");
    };
    println!("{}", json!({"status":"ready","answer":output}));
}

async fn draft(data: Value) {
    // A new recipient gets a fresh session with a single current dependency.
    let store = Arc::new(Store::open("draft.sqlite").unwrap());
    let mut cfg = config(store, "draft");
    let resource: Resource = serde_json::from_value(data["resource"].clone()).unwrap();
    cfg.execution_description.authorization_domain = Some(resource.scope.clone());
    cfg.execution_description.policy_revision = Some("policy-1".into());
    let mut grant = ContextConfig::authorized();
    grant.require_current.push(resource.clone());
    grant.facts.current.push(resource.clone());
    if !data["value"].is_null() {
        let value: CurrentValue = serde_json::from_value(data["value"].clone()).unwrap();
        grant.facts.values.push(value);
    }
    cfg.context = Some(grant);
    let model = Arc::new(Fixture {
        tool: None,
        answer: String::new(),
        requests: Mutex::default(),
    });
    let (h, mut events) = AgentRun::start(
        cfg,
        "Draft notice-A".into(),
        model.clone(),
        ToolRegistry::new(),
    );
    while events.recv().await.is_some() {}
    let outcome = h.outcome().unwrap();
    h.wait().await;
    let requests = model.requests.lock().unwrap();
    let output = match outcome {
        RunOutcome::Completed {
            output,
            stop_reason: StopReason::EndTurn,
        } => output,
        RunOutcome::Failed { error, .. } if requests.is_empty() => {
            // Pin the fixture's failure cause. Production logic uses the terminal category.
            assert!(error.contains("required context unavailable"), "{error}");
            Value::Null
        }
        other => panic!("unexpected root result {other:?}"),
    };
    println!(
        "{}",
        json!({"output":output,"requests":requests.len(),
        "input_bytes":requests.iter().map(String::len).sum::<usize>()})
    );
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let data = || serde_json::from_reader(std::io::stdin()).unwrap();
    match args[1].as_str() {
        "full" | "short" | "interrupt" => produce(&args[1]).await,
        "inspect" => inspect(data()).await,
        "draft" => draft(data()).await,
        _ => panic!("unknown command"),
    }
}
