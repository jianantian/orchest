#![cfg(feature = "sqlite-session")]
use async_trait::async_trait;
use orchest::{
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, Role, StopReason, StreamEvent, TokenUsage,
    },
    run::{AgentConfig, AgentRun},
    session::{
        input::*,
        results::{read_results, ResultOutcome, ResultQuery},
        SessionLog, SessionStore, SqliteSessionStore,
    },
    tool::{registry::ToolRegistry, ToolDef},
};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, Notify};

#[derive(Default)]
struct FakeModel {
    tools: bool,
    fail: bool,
    retry: bool,
    calls: Mutex<Vec<Vec<Message>>>,
    started: Notify,
    release: Notify,
}
#[async_trait]
impl ModelAdapter for FakeModel {
    fn provider_name(&self) -> &str {
        "mock"
    }
    fn model_name(&self) -> &str {
        "mock"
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
        let first = {
            let mut calls = self.calls.lock().unwrap();
            calls.push(messages.to_vec());
            calls.len() == 1
        };
        if first && self.tools {
            return Ok(ModelResponse {
                content: ["1", "2"]
                    .map(|id| ContentBlock::ToolUse {
                        id: id.into(),
                        name: "gate".into(),
                        input: json!({}),
                    })
                    .to_vec(),
                usage: TokenUsage::default(),
                stop_reason: StopReason::ToolUse,
                option_adjustments: vec![],
            });
        }
        if first {
            self.started.notify_one();
            self.release.notified().await
        }
        if (first && self.fail) || (self.retry && self.calls.lock().unwrap().len() == 2) {
            return Err(ModelError {
                message: "failure".into(),
                code: None,
                provider: None,
                status: Some(503),
                retry_after_secs: None,
                upstream: None,
            });
        }
        Ok(ModelResponse {
            content: vec![ContentBlock::Text("done".into())],
            usage: TokenUsage::default(),
            stop_reason: StopReason::EndTurn,
            option_adjustments: vec![],
        })
    }
}
fn submit(id: &str, mode: Mode) -> Command {
    Command::Submit(Submission {
        id: id.into(),
        role: Role::User,
        content: vec![ContentBlock::Text(id.into())],
        mode,
    })
}
fn config(store: Arc<SqliteSessionStore>) -> AgentConfig {
    AgentConfig::builder("agent", "mock/mock")
        .max_steps(12)
        .session_store(store, "s")
        .build()
        .unwrap()
}
#[tokio::test]
async fn concurrent_submit_and_withdraw() {
    let d = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteSessionStore::open(d.path().join("db")).unwrap());
    let model = Arc::new(FakeModel::default());
    let (h, _rx) = AgentRun::start(
        config(store.clone()),
        "hi".into(),
        model.clone(),
        ToolRegistry::new(),
    );
    model.started.notified().await;
    let r = h.reliable_input(None, Command::Inspect).await.unwrap();
    let a = Some(&r.address);
    let cmd = submit(
        "a",
        Mode::Correction {
            work: r.active.unwrap(),
        },
    );
    let (x, y) = tokio::join!(h.reliable_input(a, cmd.clone()), h.reliable_input(a, cmd));
    assert_eq!(x.unwrap().status, y.unwrap().status);
    assert_eq!(
        h.reliable_input(a, submit("a", Mode::FollowUp))
            .await
            .unwrap_err(),
        InputError::Conflict
    );
    for _ in 0..2 {
        assert_eq!(
            h.reliable_input(a, Command::Withdraw("a".into()))
                .await
                .unwrap()
                .status
                .unwrap()
                .state,
            State::Withdrawn
        );
    }
    h.reliable_input(
        a,
        submit(
            "race",
            Mode::Correction {
                work: r.active.unwrap(),
            },
        ),
    )
    .await
    .unwrap();
    let (_, withdraw) = tokio::join!(
        async { model.release.notify_one() },
        h.reliable_input(a, Command::Withdraw("race".into()))
    );
    h.wait().await;
    let log = SessionLog::from_events(store.read("s", 1).await.unwrap()).unwrap();
    assert_eq!(
        log.projection().inputs.status("a").unwrap().state,
        State::Withdrawn
    );
    let race = log.projection().inputs.status("race").unwrap();
    let calls = model.calls.lock().unwrap();
    let count = calls
        .iter()
        .flatten()
        .filter(|m| m.content == [ContentBlock::Text("race".into())])
        .count();
    match withdraw {
        Ok(r) => {
            assert_eq!(r.status.unwrap().state, State::Withdrawn);
            assert_eq!(race.included, None);
            assert_eq!(count, 0);
        }
        Err(InputError::Included) => {
            assert!(race.included.is_some());
            assert_eq!(count, 1);
        }
        result => panic!("unexpected withdrawal: {result:?}"),
    }
}

#[tokio::test]
async fn correction_wins_then_terminal_wins() {
    let d = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteSessionStore::open(d.path().join("db")).unwrap());
    let model = Arc::new(FakeModel::default());
    let (h, _rx) = AgentRun::start(
        config(store.clone()),
        "hi".into(),
        model.clone(),
        ToolRegistry::new(),
    );
    model.started.notified().await;
    let r = h.reliable_input(None, Command::Inspect).await.unwrap();
    let a = Some(&r.address);
    let mode = Mode::Correction {
        work: r.active.unwrap(),
    };
    for id in ["z", "a"] {
        h.reliable_input(a, submit(id, mode.clone())).await.unwrap();
    }
    model.release.notify_one();
    h.wait().await;
    let calls = model.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 2);
    for (m, id) in calls[1].iter().rev().take(2).zip(["a", "z"]) {
        assert_eq!(m.role, Role::User);
        assert_eq!(m.content, vec![ContentBlock::Text(id.into())]);
    }
    let retry = request(&*store, "s", a, submit("a", mode.clone()))
        .await
        .unwrap();
    assert_eq!(retry.status.unwrap().state, State::Completed);
    assert_eq!(
        request(&*store, "s", a, submit("b", mode))
            .await
            .unwrap_err(),
        InputError::Closed
    );
    assert_eq!(
        request(&*store, "s", a, Command::Withdraw("a".into()))
            .await
            .unwrap_err(),
        InputError::Included
    );
}

use orchest::tool::{
    Approval, JsonSchema, Tool, ToolContext, ToolError, ToolMetadata, ToolOutput, ToolSource,
};
use serde_json::{json, Value};
struct FakeTool(Arc<FakeModel>);

#[async_trait]
impl Tool for FakeTool {
    fn name(&self) -> &str {
        "gate"
    }
    fn description(&self) -> &str {
        "block second result"
    }
    fn input_schema(&self) -> &JsonSchema {
        &Value::Null
    }
    fn output_schema(&self) -> Option<&JsonSchema> {
        None
    }
    fn metadata(&self) -> &ToolMetadata {
        &ToolMetadata {
            effects: orchest::tool::ToolEffects::UNKNOWN,
            approval: Approval::Never,
            execution_mode: orchest::tool::ToolExecutionMode::Normal,
            parallelism: orchest::tool::ToolParallelism::Serial,
            cost_hint: None,
            timeout: None,
            max_output_tokens: None,
            source: ToolSource::InProcess,
        }
    }
    async fn execute(&self, _input: Value, _ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        if _ctx.tool_call_id == "2" {
            self.0.started.notify_one();
            self.0.release.notified().await;
        }
        Ok(ToolOutput::Immediate(json!({"written": true})))
    }
}

#[tokio::test]
async fn blocked_tool_group() {
    let d = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteSessionStore::open(d.path().join("db")).unwrap());
    let model = Arc::new(FakeModel {
        tools: true,
        ..Default::default()
    });
    let mut registry = ToolRegistry::new();
    registry
        .register(Arc::new(FakeTool(model.clone())))
        .unwrap();
    let (h, _rx) = AgentRun::start(config(store.clone()), "hi".into(), model.clone(), registry);
    tokio::time::timeout(std::time::Duration::from_secs(5), model.started.notified())
        .await
        .unwrap();
    let r = h.reliable_input(None, Command::Inspect).await.unwrap();
    for id in ["z", "a"] {
        h.reliable_input(
            Some(&r.address),
            submit(&format!("next-{id}"), Mode::FollowUp),
        )
        .await
        .unwrap();
        let cmd = submit(
            id,
            Mode::Correction {
                work: r.active.unwrap(),
            },
        );
        let (one, two) = tokio::join!(
            h.reliable_input(Some(&r.address), cmd.clone()),
            h.reliable_input(Some(&r.address), cmd)
        );
        let status = one.unwrap().status.unwrap();
        assert_eq!(status.state, State::Accepted);
        assert_eq!(two.unwrap().status, Some(status));
    }
    model.release.notify_one();
    h.wait().await;
    let log = SessionLog::from_events(store.read("s", 1).await.unwrap()).unwrap();
    let inputs = &log.projection().inputs;
    let z = inputs.status("next-z").unwrap();
    let a = inputs.status("next-a").unwrap();
    assert!(inputs.status("z").unwrap().terminal.unwrap() < z.work.unwrap());
    assert!(z.terminal.unwrap() < a.work.unwrap());
    assert_eq!(a.state, State::Completed);
    let calls = model.calls.lock().unwrap();
    assert_eq!(calls.len(), 4);
    for (call, id) in calls[2..].iter().zip(["next-z", "next-a"]) {
        assert_eq!(
            call.last().unwrap().content,
            vec![ContentBlock::Text(id.into())]
        );
    }
    let tail = &calls[1][calls[1].len() - 3..];
    assert_eq!(tail[0].content.len(), 2);
    assert!(tail[0]
        .content
        .iter()
        .all(|b| matches!(b, ContentBlock::ToolResult { .. })));
    assert_eq!(tail[1].content, vec![ContentBlock::Text("z".into())]);
    assert_eq!(tail[2].content, vec![ContentBlock::Text("a".into())]);
}

#[tokio::test]
async fn cancellation_retains_queue_until_resume() {
    interrupted(false).await;
    interrupted(true).await;
}
async fn interrupted(fail: bool) {
    let d = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteSessionStore::open(d.path().join("db")).unwrap());
    let model = Arc::new(FakeModel {
        fail,
        ..Default::default()
    });
    let (h, _rx) = AgentRun::start(
        config(store.clone()),
        "hi".into(),
        model.clone(),
        ToolRegistry::new(),
    );
    model.started.notified().await;
    let r = h.reliable_input(None, Command::Inspect).await.unwrap();
    let a = Some(&r.address);
    h.reliable_input(a, submit("later", Mode::FollowUp))
        .await
        .unwrap();
    h.reliable_input(
        a,
        submit(
            "now",
            Mode::Correction {
                work: r.active.unwrap(),
            },
        ),
    )
    .await
    .unwrap();
    if fail {
        model.release.notify_one()
    } else {
        h.abort()
    }
    h.wait().await;
    let query = |id: &str| request(&*store, "s", a, Command::Query(id.into()));
    assert_eq!(
        query("now").await.unwrap().status.unwrap().state,
        if fail {
            State::Failed
        } else {
            State::Cancelled
        }
    );
    assert_eq!(
        query("later").await.unwrap().status.unwrap().state,
        State::Accepted
    );
    let mut range = ResultQuery::new(r.address.clone());
    let first = read_results(&*store, &range).await.unwrap();
    assert_eq!(first.results.len(), 1);
    let terminal = &first.results[0];
    assert_eq!(
        Some(terminal.seq),
        query("now").await.unwrap().status.unwrap().terminal
    );
    assert_eq!(terminal.work_seq, r.active);
    if fail {
        assert!(matches!(terminal.outcome, ResultOutcome::Failed { .. }));
    } else {
        assert!(matches!(terminal.outcome, ResultOutcome::Aborted { .. }));
    }
    let (h, _rx) = AgentRun::resume(config(store.clone()), model.clone(), ToolRegistry::new())
        .await
        .unwrap();
    h.wait().await;
    assert_eq!(
        query("later").await.unwrap().status.unwrap().state,
        State::Completed
    );
    range.through = Some(first.through);
    assert_eq!(read_results(&*store, &range).await.unwrap(), first);
    range.after = first.through;
    range.through = None;
    let next = read_results(&*store, &range).await.unwrap();
    assert_eq!(next.results.len(), 1);
    let later = query("later").await.unwrap().status.unwrap();
    assert_eq!(later.terminal, Some(next.results[0].seq));
    assert_eq!(later.work, next.results[0].work_seq);
    assert!(matches!(
        next.results[0].outcome,
        ResultOutcome::Completed { .. }
    ));
    assert_eq!(model.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn retry_does_not_duplicate_turn() {
    use orchest::run::{BackoffStrategy, RetryPolicy};
    let d = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteSessionStore::open(d.path().join("db")).unwrap());
    let model = Arc::new(FakeModel {
        retry: true,
        ..Default::default()
    });
    let mut cfg = config(store.clone());
    cfg.retry_policy = Some(RetryPolicy {
        max_retries: 1,
        backoff: BackoffStrategy::Fixed(std::time::Duration::ZERO),
    });
    let (h, _rx) = AgentRun::start(cfg, "hi".into(), model.clone(), ToolRegistry::new());
    model.started.notified().await;
    let r = h.reliable_input(None, Command::Inspect).await.unwrap();
    h.reliable_input(
        Some(&r.address),
        submit(
            "edit",
            Mode::Correction {
                work: r.active.unwrap(),
            },
        ),
    )
    .await
    .unwrap();
    model.release.notify_one();
    h.wait().await;
    let log = SessionLog::from_events(store.read("s", 1).await.unwrap()).unwrap();
    assert_eq!(
        log.projection().inputs.status("edit").unwrap().state,
        State::Completed
    );
    assert_eq!(
        log.messages()
            .iter()
            .filter(|m| m.content == [ContentBlock::Text("edit".into())])
            .count(),
        1
    );
    let page = read_results(&*store, &ResultQuery::new(r.address))
        .await
        .unwrap();
    assert_eq!(page.results.len(), 1);
    assert_eq!(page.results[0].work_seq, r.active);
    let calls = model.calls.lock().unwrap();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[1], calls[2]);
}
