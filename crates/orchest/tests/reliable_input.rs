#![cfg(feature = "sqlite-session")]
use async_trait::async_trait;
use orchest::{
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, Role, StopReason, StreamEvent, TokenUsage,
    },
    run::{AgentConfig, AgentRun},
    session::{input::*, SessionLog, SessionStore, SqliteSessionStore},
    tool::{registry::ToolRegistry, ToolDef},
};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, Notify};

#[derive(Default)]
struct FakeModel {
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
        if first {
            self.started.notify_one();
            self.release.notified().await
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
    model.release.notify_one();
    h.wait().await;
    let log = SessionLog::from_events(store.read("s", 1).await.unwrap()).unwrap();
    assert_eq!(
        log.projection().inputs.status("a").unwrap().state,
        State::Withdrawn
    );
    assert_eq!(model.calls.lock().unwrap().len(), 1);
}
