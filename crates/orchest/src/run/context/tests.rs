#[path = "cases.rs"]
mod cases;
#[path = "dispatch.rs"]
mod dispatch;
use super::{facts::*, plan::*};
use crate::{
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, Role, StopReason, StreamEvent, TokenUsage, ToolDef,
    },
    run::{context_budget::ContextBudget, AgentConfig, AgentRun, ModelConfig},
    session::{
        summarize_args, InMemorySessionStore, SessionEventKind as Event, SessionLog, SessionStore,
    },
    tool::{
        in_process::InProcessTool, registry::ToolRegistry, Approval, ToolEffects, ToolMetadata,
        ToolOutput,
    },
};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::mpsc;

fn selection() -> Selection {
    Selection {
        authorized: true,
        ..Default::default()
    }
}
fn resource(object: &str, version: &str) -> Resource {
    Resource {
        scope: "ws1".into(),
        generation: "1".into(),
        object: object.into(),
        revision: version.into(),
        range: "all".into(),
    }
}
fn body(r: &Resource) -> Value {
    json!({"key":[r.scope,r.generation,r.object,r.revision,r.range],"text":" record".repeat(768)})
}
fn description() -> crate::session::inspection::ExecutionDescription {
    crate::session::inspection::ExecutionDescription {
        tools: Some([("read".to_owned(), Some("immutable-read-v1".to_owned()))].into()),
        authorization_domain: Some("fixture".into()),
        policy_revision: Some("p1".into()),
        ..Default::default()
    }
}
fn log_with_source() -> SessionLog {
    let mut log = SessionLog::new();
    log.append(Event::ExecutionDescribed {
        fingerprint: description().fingerprint(),
    });
    log
}
fn read(r: Resource) -> RegisteredRead {
    RegisteredRead {
        tool: "read".into(),
        input: json!({"id":r.object,"revision":r.revision}),
        digest: bound_digest(&r.key(), &digest(body(&r)["text"].as_str().unwrap())),
        source: description().fingerprint(),
        resource: r,
    }
}
fn registry() -> ToolRegistry {
    registered(|input| {
        assert_eq!(input, read(resource("A", "v1")).input);
        body(&resource("A", "v1"))
    })
}
fn registered(f: impl Fn(Value) -> Value + Send + Sync + 'static) -> ToolRegistry {
    let mut tools = ToolRegistry::new();
    tools
        .register(Arc::new(InProcessTool::new(
            "read".into(),
            "immutable fixture".into(),
            json!({"type":"object"}),
            None,
            ToolMetadata {
                effects: ToolEffects::READ_ONLY,
                approval: Approval::Never,
                ..Default::default()
            },
            Arc::new(move |input, _| {
                let result = f(input);
                Box::pin(async move { Ok(ToolOutput::Immediate(result)) })
            }),
        )))
        .unwrap();
    tools
}
fn model(window: u64) -> ModelConfig {
    let mut m = ModelConfig::default();
    m.spec.context_window_size = Some(window);
    m.options.max_tokens = Some(256);
    m
}

struct FakeReader;
#[async_trait::async_trait]
impl ModelAdapter for FakeReader {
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
        m: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        tx: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let n = m
            .iter()
            .flat_map(|m| &m.content)
            .filter(|b| matches!(b, ContentBlock::ToolUse { .. }))
            .count();
        let (block, stop_reason) = if tx.is_none() {
            (
                ContentBlock::Text("prior context".into()),
                StopReason::EndTurn,
            )
        } else if n < 10 {
            (
                ContentBlock::ToolUse {
                    id: format!("call-{n}"),
                    name: "read".into(),
                    input: read(resource("A", "v1")).input,
                },
                StopReason::ToolUse,
            )
        } else {
            (ContentBlock::Text("done".into()), StopReason::EndTurn)
        };
        Ok(ModelResponse {
            content: vec![block],
            stop_reason,
            usage: TokenUsage::default(),
            option_adjustments: vec![],
        })
    }
}

// C01, C03, C22, C25, C36. Build the log through the worker, not a pre-shrunk request.
#[tokio::test]
async fn actual_dispatches_survive_v2_roundtrip() {
    let store = Arc::new(InMemorySessionStore::new());
    let mut config = AgentConfig::builder("agent", "fixture")
        .session_store(store.clone(), "test")
        .max_steps(15)
        .build()
        .unwrap();
    config.execution_description = description();
    let (h, mut events) =
        AgentRun::start(config, "read A".into(), Arc::new(FakeReader), registry());
    while events.recv().await.is_some() {}
    h.wait().await;
    let mut log = SessionLog::from_events(store.read("test", 1).await.unwrap()).unwrap();
    log.append(Event::InstructionChanged {
        key: "rule".into(),
        text: Some("never submit".into()),
    });
    log.append(Event::UserMessage {
        content: vec![ContentBlock::Text("compare before submitting".into())],
    });
    let bytes = serde_json::to_vec(log.events()).unwrap();
    let reads = [read(resource("A", "v1"))];
    let tools = registry();
    let m = model(6000);
    let facts = Facts::collect(&log, &tools, &reads).unwrap();
    assert_eq!(facts.results.len(), 10);
    assert_eq!(facts.observations.len(), 10);
    let defs = tools.list();
    assert!(!ContextBudget::estimate(&m, &facts.messages, &defs)
        .unwrap()
        .fits());
    // Verify the existing compactor can actually summarize this exact history.
    use crate::run::{compaction, CompactionConfig, RunId};
    let mut baseline = AgentConfig::builder("agent", "fixture")
        .enable_compaction(CompactionConfig {
            threshold: 0.8,
            recent_messages: 12,
        })
        .build()
        .unwrap();
    baseline.model = m.clone();
    let adapter: Arc<dyn ModelAdapter> = Arc::new(FakeReader);
    let (tx, _rx) = mpsc::channel(32);
    let budget = ContextBudget::estimate(&m, &facts.messages, &defs).unwrap();
    let old = compaction::prepare(
        compaction::Request {
            config: &baseline,
            model: &adapter,
            history: log.messages(),
            tx: &tx,
            run_id: RunId::new(),
            step: 0,
            budget,
            used: budget.messages,
        },
        #[cfg(feature = "session-evidence")]
        None,
    )
    .await
    .unwrap();
    assert!(old.removed > 0);
    assert!(
        ContextBudget::estimate(&m, &log.projection().assemble(old.messages), &defs)
            .unwrap()
            .fits()
    );
    let plan = facts.plan(&selection(), &m, &defs).unwrap();
    assert_eq!(plan.receipts.len(), 9);
    let first = *facts.results.keys().next().unwrap();
    assert!(plan.receipts.values().all(|k| *k == first));
    assert!(facts.inputs.len() >= 3);
    for Slot(i, j) in &facts.inputs {
        assert_eq!(
            plan.messages[*i].content[*j],
            facts.messages[*i].content[*j]
        );
    }
    assert!(ContextBudget::estimate(&m, &plan.messages, &defs)
        .unwrap()
        .fits());
    assert_eq!(bytes, serde_json::to_vec(log.events()).unwrap());
    let replay = SessionLog::from_events(serde_json::from_slice(&bytes).unwrap()).unwrap();
    let rebuilt = Facts::collect(&replay, &registry(), &reads).unwrap();
    assert_eq!(rebuilt.results, facts.results);
    assert_eq!(plan, rebuilt.plan(&selection(), &m, &defs).unwrap());
    let mut gap = log.events().to_vec();
    gap.remove(4);
    assert!(SessionLog::from_events(gap).is_err());
    let mut duplicate = log.events().to_vec();
    duplicate.insert(5, duplicate[4].clone());
    assert!(SessionLog::from_events(duplicate).is_err());
    let mut removed = plan.messages.clone();
    removed.remove(first.0);
    assert_eq!(plan.validate(&facts, &removed), Err(Gap::Protocol));
    eprintln!(
        "v2 session, before={} after={} receipts={}",
        crate::run::context_budget::tokens(&facts.messages),
        crate::run::context_budget::tokens(&plan.messages),
        plan.receipts.len()
    );
}

fn observe(log: &mut SessionLog, r: &Resource, payload: Value) {
    let id = format!("c{}", log.events().len());
    let input = read(r.clone()).input;
    log.append(Event::AssistantMessage {
        content: vec![ContentBlock::ToolUse {
            id: id.clone(),
            name: "read".into(),
            input: input.clone(),
        }],
    });
    log.append(Event::ToolDispatched {
        tool_use_id: id.clone(),
        tool_name: "read".into(),
        args_summary: summarize_args(&input),
    });
    log.append(Event::ToolResult {
        tool_use_id: id,
        content: payload,
    });
}

fn history(resources: &[&Resource]) -> SessionLog {
    let mut log = log_with_source();
    for r in resources {
        observe(&mut log, r, body(r));
    }
    log
}

#[path = "live.rs"]
mod live;
