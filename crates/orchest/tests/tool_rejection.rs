//! A caller corrects a rejected model turn without repeating an earlier effect.
use async_trait::async_trait;
use orchest::{
    events::{RunDiagnostic, RuntimeEvent, ToolBatchFailure, ToolBatchRejection as Reason},
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, StopReason, StreamEvent,
    },
    run::{AgentConfig, AgentRun, RunOutcome},
    session::{InMemorySessionStore, SessionLog, SessionStore},
    tool::{
        in_process::InProcessTool, registry::ToolRegistry, Approval, ToolDef, ToolMetadata,
        ToolOutput,
    },
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

type Effects = Arc<Mutex<Vec<Value>>>;
fn tools(effects: Effects) -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    let schema = json!({
        "type":"object",
        "properties":{"n":{"type":"integer"}},
        "required":["n"],
        "additionalProperties":false
    });
    registry
        .register(Arc::new(InProcessTool::new(
            "record".into(),
            "record a number".into(),
            schema,
            None,
            ToolMetadata {
                approval: Approval::Never,
                ..Default::default()
            },
            Arc::new(move |input, _| {
                effects.lock().unwrap().push(input["n"].clone());
                Box::pin(async move { Ok(ToolOutput::Immediate(input)) })
            }),
        )))
        .unwrap();
    registry
}
fn call(id: &str, name: &str, input: Value) -> ContentBlock {
    ContentBlock::ToolUse {
        id: id.into(),
        name: name.into(),
        input,
    }
}
fn valid(id: &str, n: u32) -> ContentBlock {
    call(id, "record", json!({"n":n}))
}
struct Script(Mutex<std::vec::IntoIter<(StopReason, Vec<ContentBlock>)>>);
fn script(turns: Vec<(StopReason, Vec<ContentBlock>)>) -> Arc<Script> {
    Arc::new(Script(Mutex::new(turns.into_iter())))
}
#[async_trait]
impl ModelAdapter for Script {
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
        assert!(!format!("{messages:?}").contains("sensitive"));
        let (stop_reason, content) = self.0.lock().unwrap().next().expect("unexpected replay");
        Ok(ModelResponse {
            content,
            stop_reason,
            usage: Default::default(),
            option_adjustments: vec![],
        })
    }
}

async fn rejected(config: AgentConfig, model: Arc<Script>, effects: Effects) -> ToolBatchFailure {
    let (handle, mut events) = AgentRun::start(config, "go".into(), model, tools(effects));
    let mut observed = None;
    while let Some(event) = events.recv().await {
        if let RuntimeEvent::RunFailed { diagnostic, .. } = &event {
            assert!(!serde_json::to_string(&event).unwrap().contains("sensitive"));
            observed = diagnostic.clone();
        }
    }
    let RunOutcome::Failed { diagnostic, .. } = handle.outcome().unwrap() else {
        panic!("expected rejection")
    };
    assert_eq!(diagnostic, observed);
    let RunDiagnostic::ToolBatch(detail) = *diagnostic.unwrap() else {
        panic!("expected tool evidence")
    };
    assert!(!detail.executed);
    detail
}

#[tokio::test]
async fn rejection_identifies_the_offender_without_dispatch_or_echo() {
    use StopReason::{EndTurn, ToolUse};
    for (stop, second, reason) in [
        (EndTurn, valid("b", 2), Reason::StopReasonMismatch),
        (ToolUse, valid("sensitive", 2), Reason::DuplicateId),
        (ToolUse, valid(" ", 2), Reason::MissingId),
        (ToolUse, call("b", "", json!({})), Reason::MissingName),
        (
            ToolUse,
            call("b", "sensitive", json!({})),
            Reason::UnavailableTool,
        ),
        (
            ToolUse,
            call("b", "record", json!(["sensitive"])),
            Reason::InvalidArguments,
        ),
        (
            ToolUse,
            call("b", "record", json!({"n":1,"sensitive":3})),
            Reason::InvalidArguments,
        ),
    ] {
        let effects = Effects::default();
        let config = AgentConfig::builder("host", "fixture").build().unwrap();
        let detail = rejected(
            config,
            script(vec![(stop, vec![valid("sensitive", 1), second])]),
            effects.clone(),
        )
        .await;
        assert_eq!(detail.category, reason);
        assert_eq!(
            detail.call_index,
            (reason != Reason::StopReasonMismatch).then_some(1)
        );
        assert_eq!(
            detail.tool.as_deref(),
            (!matches!(
                reason,
                Reason::UnavailableTool | Reason::MissingName | Reason::StopReasonMismatch
            ))
            .then_some("record")
        );
        assert!(effects.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn resume_with_only_the_correction_preserves_the_prior_receipt() {
    let store = Arc::new(InMemorySessionStore::new());
    let config = AgentConfig::builder("host", "fixture")
        .session_store(store.clone(), "history")
        .build()
        .unwrap();
    let effects = Effects::default();
    let model = script(vec![
        (StopReason::ToolUse, vec![valid("prior", 1)]),
        (
            StopReason::ToolUse,
            vec![
                valid("sibling", 2),
                call("sensitive-id", "record", json!({"n":"sensitive-value"})),
            ],
        ),
    ]);
    let detail = rejected(config.clone(), model, effects.clone()).await;
    assert_eq!(
        serde_json::to_value(RunDiagnostic::ToolBatch(detail.clone())).unwrap(),
        json!({
            "source":"tool_batch","category":"invalid_arguments","tool":"record","schema_path":"/properties/n/type",
            "call_index":1,"executed":false
        })
    );
    assert_eq!(*effects.lock().unwrap(), [json!(1)]);
    let history = store.read("history", 1).await.unwrap();
    assert!(!format!("{history:?}").contains("sensitive"));
    let log = SessionLog::from_events(history).unwrap();
    assert!(log.projection().messages.iter().flat_map(|m|&m.content).any(|block|matches!(block,ContentBlock::ToolResult{tool_use_id,content} if tool_use_id=="prior" && content["n"]==1)));

    let model = script(vec![
        (StopReason::ToolUse, vec![valid("correction", 3)]),
        (StopReason::EndTurn, vec![ContentBlock::Text("done".into())]),
    ]);
    let prompt = format!("Correct the call matching {:?}", detail.schema_path);
    let (handle, mut events) =
        AgentRun::resume_with_input(config, prompt.into(), model, tools(effects.clone()))
            .await
            .unwrap();
    while events.recv().await.is_some() {}
    assert!(matches!(
        handle.outcome().unwrap(),
        RunOutcome::Completed { .. }
    ));
    assert_eq!(*effects.lock().unwrap(), [json!(1), json!(3)]);
}
