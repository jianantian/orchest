use async_trait::async_trait;
use orchest::{
    events::RuntimeEvent,
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, StopReason, StreamEvent,
    },
    run::{AgentConfig, AgentRun, Cancellation, RunOutcome},
    tool::{registry::ToolRegistry, ToolDef},
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tokio::sync::mpsc;

struct FakeModel {
    text: &'static str,
    stop: StopReason,
    requests: AtomicUsize,
}

fn schema() -> Value {
    json!({"type":"object","required":["action"],"properties":{"action":{"enum":["pass"]}},"additionalProperties":false})
}
fn config() -> AgentConfig {
    AgentConfig::builder("decision", "fixture")
        .max_steps(1)
        .result_schema(schema())
        .build()
        .unwrap()
}
#[async_trait]
impl ModelAdapter for FakeModel {
    fn provider_name(&self) -> &str {
        "fixture"
    }
    fn model_name(&self) -> &str {
        "fixture"
    }
    fn capabilities(&self) -> ModelCapabilities {
        Default::default()
    }
    async fn complete(
        &self,
        _: &[Message],
        tools: &[ToolDef],
        opts: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        self.requests.fetch_add(1, Ordering::Relaxed);
        assert!(tools.is_empty());
        let format = opts
            .generation
            .as_ref()
            .unwrap()
            .output_schema
            .as_ref()
            .unwrap();
        assert_eq!(format.schema, schema());
        if self.text == "block" {
            std::future::pending::<()>().await;
        }
        Ok(ModelResponse {
            content: if self.stop == StopReason::ToolUse {
                vec![
                    ContentBlock::Text(self.text.into()),
                    ContentBlock::ToolUse {
                        id: "forged".into(),
                        name: "unexpected".into(),
                        input: json!({}),
                    },
                ]
            } else {
                vec![ContentBlock::Text(self.text.into())]
            },
            stop_reason: self.stop.clone(),
            usage: Default::default(),
            option_adjustments: vec![],
        })
    }
}

async fn run(
    cfg: AgentConfig,
    text: &'static str,
    stop: StopReason,
    expected_requests: usize,
) -> RunOutcome {
    let model = Arc::new(FakeModel {
        text,
        stop,
        requests: AtomicUsize::new(0),
    });
    let (h, mut events) =
        AgentRun::start(cfg, "classify".into(), model.clone(), ToolRegistry::new());
    let mut completed = vec![];
    while let Some(event) = events.recv().await {
        match event {
            RuntimeEvent::RunCompleted { output, .. } => completed.push(output),
            RuntimeEvent::ModelCallStarted { .. } if text == "block" => {
                h.cancel(Cancellation::user());
            }
            RuntimeEvent::ToolDispatched { .. } => panic!("unexpected dispatch"),
            _ => {}
        }
    }
    let root = h.outcome().unwrap();
    if text != "block" {
        assert_eq!(model.requests.load(Ordering::Relaxed), expected_requests);
    }
    match &root {
        RunOutcome::Completed { output, .. } => assert_eq!(completed, std::slice::from_ref(output)),
        _ => assert!(completed.is_empty()),
    }
    root
}

#[tokio::test]
async fn validation_is_explicit_and_does_not_change_wire_only_text() {
    const GOOD: &str = r#"{"action":"pass"}"#;
    let cfg = config();
    let cfg = serde_json::from_value(serde_json::to_value(cfg).unwrap()).unwrap();
    let root = run(cfg, GOOD, StopReason::EndTurn, 1).await;
    assert!(
        matches!(root,RunOutcome::Completed{output,stop_reason:StopReason::EndTurn} if output==json!({"action":"pass"}))
    );
    let mut cfg = config();
    cfg.runtime.result_schema = None;
    cfg.model.options.generation = Some(Box::new(orchest_protocol::GenerationOptions {
        output_schema: Some(orchest_protocol::OutputSchema {
            name: "wire".into(),
            schema: schema(),
        }),
        ..Default::default()
    }));
    assert!(
        matches!(run(cfg,GOOD,StopReason::EndTurn,1).await,RunOutcome::Completed{output,..} if output==GOOD)
    );
}

#[tokio::test]
async fn invalid_or_truncated_text_never_yields_a_success() {
    for (text, stop) in [
        ("not JSON", StopReason::EndTurn),
        ("[]", StopReason::EndTurn),
        ("{}", StopReason::EndTurn),
        (r#"{"action":"private"}"#, StopReason::EndTurn),
        (
            r#"{"action":"private","\u0061ction":"pass"}"#,
            StopReason::EndTurn,
        ),
        (r#"{"action":"pass"}"#, StopReason::MaxTokens),
        (r#"{"action":"pass"}"#, StopReason::Refusal),
    ] {
        assert!(
            matches!(run(config(),text,stop,1).await,RunOutcome::Failed{error,..} if !error.contains("private"))
        );
    }
    assert!(matches!(
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            run(config(), "block", StopReason::EndTurn, 0)
        )
        .await
        .unwrap(),
        RunOutcome::Aborted { .. }
    ));
}

#[tokio::test]
async fn malformed_schema_external_refs_and_conflicting_formats_fail_before_request() {
    for schema in [
        json!(false),
        json!({"type":"invalid"}),
        json!({"type":"string"}),
        json!({"$ref":"https://invalid.example/schema"}),
    ] {
        let mut cfg = config();
        cfg.runtime.result_schema = Some(schema);
        assert!(matches!(
            run(cfg, "", StopReason::EndTurn, 0).await,
            RunOutcome::Failed { .. }
        ));
    }
    let mut cfg = config();
    cfg.model.options.generation = Some(Box::new(orchest_protocol::GenerationOptions {
        output_schema: Some(orchest_protocol::OutputSchema {
            name: "other".into(),
            schema: json!({"type":"object"}),
        }),
        ..Default::default()
    }));
    assert!(matches!(
        run(cfg, "", StopReason::EndTurn, 0).await,
        RunOutcome::Failed { .. }
    ));
    let mut cfg = config();
    cfg.model.options.response_format = orchest_protocol::ResponseFormat::JsonObject;
    assert!(matches!(
        run(cfg, "", StopReason::EndTurn, 0).await,
        RunOutcome::Failed { .. }
    ));
}

#[cfg(feature = "sqlite-session")]
#[tokio::test]
async fn reopening_sqlite_recovers_one_validated_result() {
    use orchest::session::{SessionEventKind, SessionStore, SqliteSessionStore};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.db");
    let cfg = AgentConfig::builder("decision", "fixture")
        .result_schema(schema())
        .session_store(
            Arc::new(SqliteSessionStore::open(&path).unwrap()),
            "decision",
        )
        .build()
        .unwrap();
    let RunOutcome::Completed { output, .. } =
        run(cfg, r#"{"action":"pass"}"#, StopReason::EndTurn, 1).await
    else {
        panic!("missing result")
    };
    let db = SqliteSessionStore::open(&path).unwrap();
    let stored: Vec<_> = db
        .read("decision", 1)
        .await
        .unwrap()
        .into_iter()
        .filter_map(|event| match event.kind {
            SessionEventKind::RunEnded { output, .. } => Some(output),
            _ => None,
        })
        .collect();
    assert_eq!(stored, [output]);
}

#[tokio::test]
async fn unexpected_tool_cannot_turn_a_decision_into_a_loop() {
    let mut cfg = config();
    cfg.runtime.max_steps = 4;
    assert!(matches!(
        run(cfg, r#"{"action":"pass"}"#, StopReason::ToolUse, 1).await,
        RunOutcome::Failed { .. }
    ));
}
