//! Exercise the real worker, including supervised failures and request retries.
use super::*;
use crate::events::{RunFailureKind, RuntimeEvent};
use crate::hook::{Hook, ModelHookAction, ModelHookContext};
use crate::model::{
    ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
    RequestOptions, Role, StopReason, StreamEvent, TokenUsage, ToolDef,
};
use crate::session::{InMemorySessionStore, SessionEventKind, SessionStore};
use crate::tool::registry::ToolRegistry;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, Notify};

#[derive(Default)]
struct FakeModel {
    calls: Mutex<Vec<(bool, Vec<Message>)>>,
    tool: bool,
    timeout: bool,
    overflow: bool,
    block: bool,
    started: Notify,
    summary: Option<String>,
}

#[async_trait::async_trait]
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
        tx: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let summary = tx.is_none();
        let first = {
            let mut calls = self.calls.lock().unwrap();
            let first = calls.iter().all(|(summary, _)| *summary);
            calls.push((summary, messages.to_vec()));
            first
        };
        if summary && self.block {
            self.started.notify_one();
            std::future::pending::<()>().await;
        }
        if !summary && first && self.tool {
            return Ok(ModelResponse {
                content: vec![ContentBlock::ToolUse {
                    id: "lookup".into(),
                    name: "echo".into(),
                    input: serde_json::json!({"data":" value".repeat(135)}),
                }],
                usage: TokenUsage {
                    input_tokens: 399,
                    ..Default::default()
                },
                stop_reason: StopReason::ToolUse,
                option_adjustments: vec![],
            });
        }
        if !summary && self.overflow {
            let mut error = ModelError::internal("private detail", "context_window_exceeded");
            error.status = Some(500);
            return Err(error);
        }
        if !summary && first && self.timeout {
            return Err(ModelError::internal("timeout", "timeout"));
        }
        Ok(ModelResponse {
            content: vec![ContentBlock::Text(if summary {
                self.summary.clone().unwrap_or("old history".into())
            } else {
                "answer".into()
            })],
            usage: TokenUsage {
                input_tokens: 399,
                ..Default::default()
            },
            stop_reason: StopReason::EndTurn,
            option_adjustments: vec![],
        })
    }
}

fn msg(role: Role, text: &str) -> Message {
    Message {
        role,
        content: vec![ContentBlock::Text(text.into())],
    }
}
fn history() -> Vec<Message> {
    vec![
        msg(Role::User, &" prior".repeat(170)),
        msg(Role::Assistant, "ok"),
    ]
}
fn correction() -> String {
    format!("scope B{}", " latest".repeat(240))
}
fn config(store: Arc<dyn SessionStore>) -> AgentConfig {
    let mut cfg = AgentConfig::builder("test", "fixture")
        .system_prompt("rules")
        .enable_compaction(CompactionConfig {
            threshold: 0.5,
            recent_messages: 1,
        })
        .retry_policy(RetryPolicy {
            max_retries: 1,
            backoff: BackoffStrategy::Fixed(Duration::ZERO),
        })
        .build()
        .unwrap()
        .with_session_store(store, "session");
    cfg.model.spec.context_window_size = Some(400);
    cfg.supervision_strategy = SupervisionStrategy::Restart { max_retries: 1 };
    cfg
}
async fn drain((run, mut rx): (RunHandle, EventReceiver)) -> Vec<RuntimeEvent> {
    let mut events = vec![];
    while let Some(e) = rx.recv().await {
        events.push(e);
    }
    run.wait().await;
    events
}
struct Extra;
#[async_trait::async_trait]
impl Hook for Extra {
    async fn before_model(&self, ctx: &mut ModelHookContext) -> ModelHookAction {
        ctx.messages.push(msg(Role::User, &" optional".repeat(500)));
        ModelHookAction::Continue
    }
    async fn on_context_overflow(&self, ctx: &mut ModelHookContext, _: u64) -> ModelHookAction {
        ctx.messages.pop();
        ModelHookAction::Continue
    }
}

#[tokio::test]
async fn optional_input_can_be_removed_without_summary() {
    let store = Arc::new(InMemorySessionStore::new());
    let model = Arc::new(FakeModel::default());
    let events = drain(AgentRun::start(
        config(store.clone()).with_hook(Arc::new(Extra)),
        "go".into(),
        model.clone(),
        ToolRegistry::new(),
    ))
    .await;
    assert!(events
        .iter()
        .any(|e| matches!(e, RuntimeEvent::RunCompleted { .. })));
    let log = store.read("session", 1).await.unwrap();
    assert!(!serde_json::to_string(&log).unwrap().contains("optional"));
    let calls = model.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].1,
        vec![msg(Role::System, "rules"), msg(Role::User, "go")]
    );
}

#[tokio::test]
async fn preflight_reuses_validated_projection_on_retry() {
    retry(false).await;
    retry(true).await;
}

fn managed(mut cfg: AgentConfig) -> AgentConfig {
    let mut context = context::ContextConfig::authorized();
    context.allow_summary = true;
    cfg.context = Some(context);
    cfg.execution_description.authorization_domain = Some("org".into());
    cfg.execution_description.policy_revision = Some("1".into());
    cfg
}

#[derive(Default)]
struct Attempts(std::sync::atomic::AtomicUsize);
#[async_trait::async_trait]
impl Hook for Attempts {
    async fn before_model(&self, _: &mut ModelHookContext) -> ModelHookAction {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        ModelHookAction::Continue
    }
}

async fn retry(use_context: bool) {
    let store = Arc::new(InMemorySessionStore::new());
    let model = Arc::new(FakeModel {
        timeout: true,
        ..Default::default()
    });
    let attempts = Arc::new(Attempts::default());
    let mut cfg = config(store.clone());
    if use_context {
        cfg = managed(cfg).with_hook(attempts.clone());
    }
    let events = drain(AgentRun::start_with_messages(
        cfg,
        history(),
        correction().into(),
        model.clone(),
        ToolRegistry::new(),
    ))
    .await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, RuntimeEvent::RunCompleted { .. })),
        "{events:?}"
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, RuntimeEvent::ContextCompacted { .. }))
            .count(),
        1
    );
    let log = store.read("session", 1).await.unwrap();
    assert_eq!(
        log.iter()
            .filter(|e| matches!(e.kind, SessionEventKind::Compacted { .. }))
            .count(),
        1
    );
    let calls = model.calls.lock().unwrap();
    assert_eq!(
        calls.iter().map(|c| c.0).collect::<Vec<_>>(),
        [true, false, false]
    );
    if use_context {
        assert_eq!(attempts.0.load(std::sync::atomic::Ordering::SeqCst), 2);
    }
    assert_eq!(calls[1], calls[2]);
    assert_eq!(calls[1].1.last(), Some(&msg(Role::User, &correction())));
    assert!(!serde_json::to_string(&calls[0])
        .unwrap()
        .contains("scope B"));
}

#[tokio::test]
async fn rejected_candidates_and_provider_errors_are_terminal() {
    for (model, history, input, count) in [
        (
            FakeModel {
                overflow: true,
                ..Default::default()
            },
            vec![],
            "go".into(),
            1,
        ),
        (
            FakeModel {
                summary: Some(" ".into()),
                ..Default::default()
            },
            history(),
            correction(),
            1,
        ),
        (
            FakeModel {
                summary: Some(" too".repeat(300)),
                ..Default::default()
            },
            history(),
            correction(),
            1,
        ),
        (FakeModel::default(), vec![], " too".repeat(500), 0),
        (
            FakeModel::default(),
            vec![
                msg(Role::User, &" big".repeat(600)),
                msg(Role::Assistant, "done"),
            ],
            correction(),
            0,
        ),
    ] {
        let store = Arc::new(InMemorySessionStore::new());
        let model = Arc::new(model);
        let events = drain(AgentRun::start_with_messages(
            config(store.clone()),
            history,
            input.into(),
            model.clone(),
            ToolRegistry::new(),
        ))
        .await;
        assert!(
            events.iter().any(|e| matches!(
                e,
                RuntimeEvent::RunFailed {
                    kind: RunFailureKind::ContextWindowExceeded,
                    ..
                }
            )),
            "{events:?}"
        );
        assert!(!events.iter().any(|e| matches!(
            e,
            RuntimeEvent::ContextCompacted { .. } | RuntimeEvent::ModelRetry { .. }
        )));
        assert_eq!(model.calls.lock().unwrap().len(), count);
        assert!(!store
            .read("session", 1)
            .await
            .unwrap()
            .iter()
            .any(|e| matches!(e.kind, SessionEventKind::Compacted { .. })));
    }
}

#[tokio::test]
async fn cancellation_during_summary_does_not_dispatch() {
    cancel_summary(false).await;
    cancel_summary(true).await;
}

async fn cancel_summary(use_context: bool) {
    let model = Arc::new(FakeModel {
        block: true,
        ..Default::default()
    });
    let mut cfg = config(Arc::new(InMemorySessionStore::new()));
    if use_context {
        cfg = managed(cfg);
    }
    let (run, rx) = AgentRun::start_with_messages(
        cfg,
        history(),
        correction().into(),
        model.clone(),
        ToolRegistry::new(),
    );
    tokio::time::timeout(Duration::from_secs(5), model.started.notified())
        .await
        .unwrap();
    run.abort();
    let events = drain((run, rx)).await;
    assert!(!events.iter().any(|e| matches!(
        e,
        RuntimeEvent::ContextCompacted { .. } | RuntimeEvent::ToolCallStarted { .. }
    )));
    assert_eq!(model.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn large_tool_result_bypasses_cooldown_and_stays_paired() {
    let store = Arc::new(InMemorySessionStore::new());
    let mut cfg = config(store);
    cfg.model.spec.context_window_size = Some(550);
    let model = Arc::new(FakeModel {
        tool: true,
        ..Default::default()
    });
    let mut tools = ToolRegistry::new();
    tools
        .register(Arc::new(super::tests::FakeTool::echo()))
        .unwrap();
    let events = drain(AgentRun::start_with_messages(
        cfg,
        history(),
        correction().into(),
        model.clone(),
        tools,
    ))
    .await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, RuntimeEvent::RunCompleted { .. })),
        "{events:?}"
    );
    let calls = model.calls.lock().unwrap();
    assert_eq!(
        calls.iter().map(|c| c.0).collect::<Vec<_>>(),
        [false, true, true, false]
    );
    let final_input = &calls[3].1;
    assert!(final_input
        .iter()
        .any(|m| matches!(&m.content[0],ContentBlock::ToolUse{id,..} if id=="lookup")));
    assert!(final_input.iter().any(|m|matches!(&m.content[0],ContentBlock::ToolResult{tool_use_id,..} if tool_use_id=="lookup")));
}

#[cfg(feature = "sqlite-session")]
#[tokio::test]
async fn sqlite_reopen_checks_committed_projection_and_recovery() {
    use crate::session::{SessionLog, SessionMeta, SqliteSessionStore};
    for outcome in ["ok", "invalid", "cancel", "local"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.sqlite");
        let store = Arc::new(SqliteSessionStore::open(&path).unwrap());
        let mut initial = SessionLog::new();
        initial.append(SessionEventKind::RunStarted {
            run_id: crate::run::RunId::new(),
            agent_name: "test".into(),
        });
        initial.append_message(msg(Role::System, "rules"));
        initial.append(SessionEventKind::InstructionChanged {
            key: "scope".into(),
            text: Some("use B".into()),
        });
        initial.append(SessionEventKind::PermissionGranted {
            tool_name: "read".into(),
            key: "grant".into(),
        });
        for m in history() {
            initial.append_message(m);
        }
        initial.append_message(msg(Role::User, &correction()));
        store
            .put_meta(&SessionMeta::new("session", "test"))
            .await
            .unwrap();
        store.append("session", initial.events()).await.unwrap();
        store.flush("session").await.unwrap();
        drop(store);
        let store = Arc::new(SqliteSessionStore::open(&path).unwrap());
        let mut cfg = config(store.clone());
        if outcome == "local" {
            cfg.model.spec.context_window_size = Some(1);
        }
        #[cfg(feature = "session-evidence")]
        let evidence = {
            use crate::session::evidence::{EvidenceLimits, EvidenceStore};
            let db = EvidenceStore::open(
                dir.path().join("evidence.sqlite"),
                EvidenceLimits::default(),
            )
            .await
            .unwrap();
            let capture = db.bind(store.clone(), "session");
            cfg = cfg.with_session_evidence(capture.clone());
            capture
        };
        let model = Arc::new(FakeModel {
            block: outcome == "cancel",
            timeout: outcome == "ok",
            summary: (outcome == "invalid").then(String::new),
            ..Default::default()
        });
        let (run, rx) = AgentRun::resume(cfg, model.clone(), ToolRegistry::new())
            .await
            .unwrap();
        if outcome == "cancel" {
            tokio::time::timeout(Duration::from_secs(5), model.started.notified())
                .await
                .unwrap();
            run.abort();
        }
        let events = drain((run, rx)).await;
        assert_eq!(
            events
                .iter()
                .any(|e| matches!(e, RuntimeEvent::RunCompleted { .. })),
            outcome == "ok"
        );
        let expected = match outcome {
            "ok" => vec![true, false, false],
            "local" => vec![],
            _ => vec![true],
        };
        assert_eq!(
            model
                .calls
                .lock()
                .unwrap()
                .iter()
                .map(|c| c.0)
                .collect::<Vec<_>>(),
            expected
        );
        #[cfg(feature = "session-evidence")]
        {
            use crate::session::evidence::{
                AttemptPurpose, CompactionOutcome, EvidenceKind, LocalDecision,
            };
            let records = evidence.read(None, 128).await.unwrap().records;
            let attempts = records
                .iter()
                .filter_map(|r| match r.kind {
                    EvidenceKind::AttemptStarted { purpose, .. } => {
                        Some(purpose == AttemptPurpose::CompactionSummary)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(attempts, expected);
            assert_eq!(
                records
                    .iter()
                    .any(|r| matches!(r.kind, EvidenceKind::CompactionApplied { .. })),
                outcome == "ok"
            );
            if outcome == "cancel" {
                assert!(records.iter().any(|r| matches!(
                    r.kind,
                    EvidenceKind::AttemptFinished {
                        outcome: crate::session::evidence::AttemptOutcome::Cancelled,
                        ..
                    }
                )));
            }
            if outcome == "invalid" {
                assert!(records.iter().any(|r| matches!(
                    r.kind,
                    EvidenceKind::CompactionFinished {
                        outcome: CompactionOutcome::SummaryReturned,
                        ..
                    }
                )));
            }
            if outcome == "local" {
                assert!(records.iter().any(|r| matches!(
                    r.kind,
                    EvidenceKind::LocalDecision {
                        decision: LocalDecision::ContextRejected
                    }
                )));
            }
            drop(evidence);
        }
        store.flush("session").await.unwrap();
        let saved = SessionLog::from_events(store.read("session", 1).await.unwrap()).unwrap();
        drop(store);
        let store = Arc::new(SqliteSessionStore::open(&path).unwrap());
        let restored = SessionLog::from_events(store.read("session", 1).await.unwrap()).unwrap();
        assert_eq!(saved.projection(), restored.projection());
        assert!(restored.projection().session_grants.contains("grant"));
        assert_eq!(
            restored
                .events()
                .iter()
                .filter(|e| matches!(e.kind, SessionEventKind::Compacted { .. }))
                .count(),
            usize::from(outcome == "ok")
        );
        if outcome == "ok" {
            let next = Arc::new(FakeModel::default());
            let run = AgentRun::resume(config(store), next.clone(), ToolRegistry::new())
                .await
                .unwrap();
            drain(run).await;
            assert_eq!(
                next.calls.lock().unwrap()[0].1,
                restored.projection().model_messages()
            );
        }
    }
}
