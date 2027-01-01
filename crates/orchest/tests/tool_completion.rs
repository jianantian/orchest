//! A user-visible effect and an ordinary tool receipt can be identical.
//! Only the host tool's typed decision permits the root to finish.
use async_trait::async_trait;
use orchest::{
    events::{RunFailureKind, RuntimeEvent},
    hook::{Hook, HookAction, ToolHookContext},
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, StopReason, StreamEvent, TokenUsage,
    },
    run::{AgentConfig, AgentRun, Cancellation, RunOutcome},
    session::{InMemorySessionStore, SessionEventKind as K, SessionStore},
    tool::{
        in_process::InProcessTool, registry::ToolRegistry, Approval, ToolDef, ToolEffects,
        ToolError, ToolMetadata, ToolOutput, ToolParallelism,
    },
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering::SeqCst},
    Arc,
};
use tokio::sync::mpsc;

struct FakeModel {
    actions: &'static [&'static str],
    calls: AtomicUsize,
    interrupt: bool,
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
        ModelCapabilities::default()
    }

    async fn complete(
        &self,
        messages: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let first = self.calls.fetch_add(1, SeqCst) == 0;
        let (content, stop_reason) = if first {
            let calls = self
                .actions
                .iter()
                .enumerate()
                .map(|(index, action)| ContentBlock::ToolUse {
                    id: index.to_string(),
                    name: "deliver".into(),
                    input: json!({"action":action}),
                })
                .collect();
            (calls, StopReason::ToolUse)
        } else {
            let receipts = messages
                .iter()
                .flat_map(|m| &m.content)
                .filter(|b| matches!(b, ContentBlock::ToolResult { .. }))
                .count();
            assert_eq!(receipts, self.actions.len());
            if self.interrupt {
                return Err(ModelError::internal("fixture", "summary interrupted"));
            }
            let text = if self.actions.contains(&"invalid") {
                r#"{"ok":true}"#
            } else {
                "corrected"
            };
            (vec![ContentBlock::Text(text.into())], StopReason::EndTurn)
        };
        Ok(ModelResponse {
            content,
            stop_reason,
            usage: TokenUsage {
                input_tokens: 5,
                ..Default::default()
            },
            option_adjustments: vec![],
        })
    }
}

struct FakeHook;
#[async_trait]
impl Hook for FakeHook {
    async fn before_tool(&self, ctx: &mut ToolHookContext) -> HookAction {
        if ctx.tool_input["action"] == "skip" {
            HookAction::Skip
        } else {
            HookAction::Continue
        }
    }
    async fn after_tool(&self, ctx: &mut ToolHookContext) -> HookAction {
        match ctx.tool_input["action"].as_str() {
            Some("abort") => return HookAction::Abort("blocked".into()),
            Some("rewrite") => ctx.tool_output = Some(json!("approved")),
            _ => {}
        }
        HookAction::Continue
    }
}

fn receipt() -> Value {
    json!({"message_id":"receipt-7","state":"stored"})
}

fn complete(output: Value) -> ToolOutput {
    ToolOutput::Complete {
        receipt: receipt(),
        output,
    }
}

fn registry(counter: Arc<AtomicUsize>, parallel: bool, limit: Option<u64>) -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    let mut meta = ToolMetadata {
        approval: Approval::Never,
        max_output_tokens: limit,
        ..Default::default()
    };
    if parallel {
        meta.effects = ToolEffects::of([]);
        meta.parallelism = ToolParallelism::ParallelSafe;
    }
    registry
        .register(Arc::new(InProcessTool::new(
            "deliver".into(),
            "Fixture".into(),
            json!({"type":"object","required":["action"]}),
            None,
            meta,
            Arc::new(move |input, ctx| {
                counter.fetch_add(1, SeqCst);
                Box::pin(async move {
                    match input["action"].as_str().unwrap() {
                        "continue" => Ok(ToolOutput::Immediate(receipt())),
                        "error" => Err(ToolError::fatal("try another path")),
                        "slow" => {
                            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
                            Ok(ToolOutput::Immediate(json!("other")))
                        }
                        "cancel" => {
                            ctx.cancel.cancel(Cancellation::user());
                            Ok(complete(json!("delivered")))
                        }
                        "object" => Ok(complete(json!({"ok":true}))),
                        "invalid" => Ok(complete(json!({"ok":false}))),
                        "long" => Ok(complete(json!("too long ".repeat(100)))),
                        _ => Ok(complete(json!("delivered"))),
                    }
                })
            }),
        )))
        .unwrap();
    registry
}

#[derive(Default)]
struct Case {
    parallel: bool,
    interrupt: bool,
    hooks: bool,
    schema: bool,
    budget: bool,
    limit: Option<u64>,
    one_step: bool,
}

struct Trace {
    outcome: RunOutcome,
    calls: usize,
    executions: usize,
    receipts: Vec<(String, Value)>,
    terminals: usize,
    parallel: bool,
}

impl Trace {
    fn completed(&self, expected: Value) {
        assert_eq!(self.terminals, 1);
        assert!(
            matches!(&self.outcome, RunOutcome::Completed{output, stop_reason: StopReason::EndTurn} if *output == expected),
            "{:?}",
            self.outcome
        );
    }
}

impl Case {
    async fn run(self, actions: &'static [&'static str]) -> Trace {
        let store = Arc::new(InMemorySessionStore::default());
        let mut builder = AgentConfig::builder("host", "fixture")
            .max_steps(if self.one_step { 1 } else { 3 })
            .session_store(store.clone(), "s");
        if self.parallel {
            builder = builder.enable_parallel_tools();
        }
        if self.schema {
            builder = builder.result_schema(
                json!({"type":"object","required":["ok"],"properties":{"ok":{"const":true}}}),
            );
        }
        if self.budget {
            builder = builder.max_tokens(4);
        }
        let mut cfg = builder.build().unwrap();
        if self.hooks {
            cfg = cfg.with_hook(Arc::new(FakeHook));
        }
        let executions = Arc::new(AtomicUsize::new(0));
        let model = Arc::new(FakeModel {
            actions,
            calls: AtomicUsize::new(0),
            interrupt: self.interrupt,
        });
        let (handle, mut rx) = AgentRun::start_with_messages(
            cfg,
            vec![],
            "go".into(),
            model.clone(),
            registry(executions.clone(), self.parallel, self.limit),
        );
        let mut terminals = 0;
        let mut parallel = false;
        while let Some(event) = rx.recv().await {
            match event {
                RuntimeEvent::ToolCallBatchStarted { .. } => parallel = true,
                RuntimeEvent::RunCompleted { .. } => terminals += 1,
                _ => {}
            }
        }
        let events = store.read("s", 1).await.unwrap();
        let receipts = events
            .iter()
            .filter_map(|e| match &e.kind {
                K::ToolResult {
                    tool_use_id,
                    content,
                } => Some((tool_use_id.clone(), content.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e.kind, K::RunEnded { .. }))
                .count(),
            terminals
        );
        if terminals == 1 {
            assert_eq!(
                events
                    .iter()
                    .filter(|e| matches!(e.kind, K::AssistantMessage { .. }))
                    .count(),
                model.calls.load(SeqCst)
            );
        }
        Trace {
            outcome: handle.outcome().unwrap(),
            calls: model.calls.load(SeqCst),
            executions: executions.load(SeqCst),
            receipts,
            terminals,
            parallel,
        }
    }
}

#[tokio::test]
async fn only_explicit_completion_skips_the_failing_summary() {
    let ordinary = Case {
        interrupt: true,
        ..Default::default()
    }
    .run(&["continue"])
    .await;
    assert_eq!((ordinary.calls, ordinary.executions), (2, 1));
    assert!(matches!(ordinary.outcome, RunOutcome::Failed { .. }));
    let direct = Case {
        interrupt: true,
        one_step: true,
        ..Default::default()
    }
    .run(&["finish"])
    .await;
    assert_eq!((direct.calls, direct.executions), (1, 1));
    assert_eq!(direct.receipts, ordinary.receipts);
    assert_eq!(direct.receipts, [("0".into(), receipt())]);
    direct.completed(json!("delivered"));
}

#[tokio::test]
async fn wait_for_the_whole_batch_even_when_the_selected_call_finishes_first() {
    for parallel in [false, true] {
        let run = |actions| {
            Case {
                parallel,
                ..Default::default()
            }
            .run(actions)
        };
        let t = run(&["slow", "finish"]).await;
        assert_eq!(t.parallel, parallel);
        assert_eq!(t.calls, 1);
        assert_eq!(
            t.receipts,
            [("0".into(), json!("other")), ("1".into(), receipt())]
        );
        t.completed(json!("delivered"));
        for pair in [
            &["finish", "error"],
            &["error", "finish"],
            &["finish", "finish"],
        ] {
            let t = run(pair).await;
            assert_eq!(t.parallel, parallel);
            assert_eq!((t.calls, t.executions, t.receipts.len()), (2, 2, 2));
            t.completed(json!("corrected"));
        }
    }
}

#[tokio::test]
async fn receipt_shape_truncation_and_hooks_are_respected() {
    let run = |actions| {
        Case {
            hooks: true,
            ..Default::default()
        }
        .run(actions)
    };
    let t = run(&["rewrite"]).await;
    assert_eq!(t.receipts[0].1, json!("approved"));
    t.completed(json!("corrected"));
    let t = run(&["finish", "skip"]).await;
    assert_eq!((t.executions, t.receipts.len()), (1, 2));
    t.completed(json!("corrected"));
    let t = run(&["abort"]).await;
    assert!(matches!(t.outcome, RunOutcome::Failed { .. }));
    let t = Case {
        limit: Some(64),
        ..Default::default()
    }
    .run(&["long"])
    .await;
    t.completed(json!("corrected"));
    let run = |actions| {
        Case {
            schema: true,
            ..Default::default()
        }
        .run(actions)
    };
    let t = run(&["object"]).await;
    assert_eq!(t.calls, 1);
    t.completed(json!({"ok":true}));
    let t = run(&["invalid"]).await;
    assert_eq!(t.calls, 2);
    t.completed(json!({"ok":true}));
}

#[tokio::test]
async fn cancellation_and_overspend_are_not_success() {
    let t = Case::default().run(&["cancel"]).await;
    assert_eq!((t.calls, t.receipts.len(), t.terminals), (1, 1, 0));
    assert!(matches!(t.outcome, RunOutcome::Aborted { .. }));
    let t = Case {
        budget: true,
        ..Default::default()
    }
    .run(&["finish"])
    .await;
    assert_eq!((t.calls, t.receipts.len(), t.terminals), (1, 1, 0));
    assert!(matches!(
        t.outcome,
        RunOutcome::Failed {
            kind: RunFailureKind::BudgetExceeded,
            ..
        }
    ));
}

#[cfg(feature = "sqlite-session")]
#[tokio::test]
async fn a_pending_correction_wins_and_sqlite_reopens_with_one_committed_result() {
    use orchest::{
        model::Role,
        session::{
            input::{Command, Mode, Submission},
            results::{read_results, ResultOutcome, ResultQuery},
            SqliteSessionStore,
        },
    };
    use tokio::sync::Notify;

    for correct in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session");
        let config = AgentConfig::builder("host", "fixture")
            .session_store(Arc::new(SqliteSessionStore::open(&path).unwrap()), "s")
            .build()
            .unwrap();
        let model = Arc::new(FakeModel {
            actions: &["finish"],
            calls: AtomicUsize::new(0),
            interrupt: false,
        });
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let gate = (started.clone(), release.clone());
        let mut tools = ToolRegistry::new();
        tools
            .register(Arc::new(InProcessTool::new(
                "deliver".into(),
                "Fixture".into(),
                json!({"type":"object"}),
                None,
                ToolMetadata {
                    approval: Approval::Never,
                    ..Default::default()
                },
                Arc::new(move |_, _| {
                    let (entered, go) = gate.clone();
                    Box::pin(async move {
                        entered.notify_one();
                        go.notified().await;
                        Ok(complete(json!("delivered")))
                    })
                }),
            )))
            .unwrap();
        let (handle, mut events) = AgentRun::start(config, "go".into(), model.clone(), tools);
        tokio::time::timeout(std::time::Duration::from_secs(10), started.notified())
            .await
            .unwrap();
        let info = handle.reliable_input(None, Command::Inspect).await.unwrap();
        if correct {
            handle
                .reliable_input(
                    Some(&info.address),
                    Command::Submit(Submission {
                        id: "later".into(),
                        role: Role::User,
                        content: vec![ContentBlock::Text("please revise".into())],
                        mode: Mode::Correction {
                            work: info.active.unwrap(),
                        },
                    }),
                )
                .await
                .unwrap();
        }
        release.notify_one();
        while events.recv().await.is_some() {}
        let expected = if correct { "corrected" } else { "delivered" };
        assert_eq!(model.calls.load(SeqCst), if correct { 2 } else { 1 });
        assert!(
            matches!(handle.outcome().unwrap(),RunOutcome::Completed {output, stop_reason:StopReason::EndTurn} if output==expected)
        );
        let store = SqliteSessionStore::open(&path).unwrap();
        let page = read_results(&store, &ResultQuery::new(info.address))
            .await
            .unwrap();
        assert_eq!(page.results.len(), 1);
        assert!(
            matches!(&page.results[0].outcome,ResultOutcome::Completed{output,stop_reason:StopReason::EndTurn} if output==expected)
        );
        let log = store.read("s", 1).await.unwrap();
        assert_eq!(
            log.iter()
                .filter(|ev| matches!(&ev.kind,K::ToolResult{content,..} if *content==receipt()))
                .count(),
            1
        );
    }
}
