//! A host with one primary stream, a shared handle and no probing subscription.
use async_trait::async_trait;
use orchest::{
    events::RuntimeEvent,
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, Role, StopReason, StreamEvent, TokenUsage,
    },
    run::{
        AgentConfig, AgentRun, CancelReason, Cancellation, LiveInput, RunControlError, RunOutcome,
        RunOutcomeError,
    },
    tool::{registry::ToolRegistry, ToolDef},
};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, Notify};

#[derive(Default)]
struct Model {
    calls: Mutex<Vec<Vec<Message>>>,
    release: Notify,
    another_step: bool,
}

#[async_trait]
impl ModelAdapter for Model {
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
        let first = {
            let mut calls = self.calls.lock().unwrap();
            calls.push(messages.to_vec());
            calls.len() == 1
        };
        if first {
            self.release.notified().await;
        }
        let (block, stop_reason) = if first && self.another_step {
            (
                ContentBlock::ToolUse {
                    id: "call".into(),
                    name: "missing".into(),
                    input: serde_json::json!({}),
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
fn config() -> AgentConfig {
    AgentConfig::new("host", Default::default())
}

#[tokio::test]
async fn shared_owner_separates_queuing_acceptance_and_final_result() {
    let model = Arc::new(Model {
        another_step: true,
        ..Default::default()
    });
    let mut cfg = config();
    cfg.runtime.event_channel_capacity = 1;
    let (handle, mut events) =
        AgentRun::start_with_messages(cfg, vec![], "go".into(), model.clone(), ToolRegistry::new());
    let handle = Arc::new(handle);
    let owner = Arc::clone(&handle);
    let message = owner
        .submit_live(LiveInput::Message("edit".into()))
        .await
        .unwrap();
    let instruction = owner
        .submit_live(LiveInput::Steer("constraint".into()))
        .await
        .unwrap();
    assert!(matches!(handle.outcome(), Err(RunOutcomeError::Pending)));
    model.release.notify_one();
    while events.recv().await.is_some() {}
    message.accepted().await.unwrap();
    instruction.accepted().await.unwrap();
    let calls = model.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    for (text, role) in [("edit", Role::User), ("constraint", Role::System)] {
        assert_eq!(
            calls[1]
                .iter()
                .filter(|m| m.role == role
                    && matches!(&m.content[..], [ContentBlock::Text(s)] if s == text))
                .count(),
            1
        );
    }
    assert!(
        matches!(owner.outcome(), Ok(RunOutcome::Completed {output,stop_reason:StopReason::EndTurn}) if output == "done")
    );
    assert!(!handle.cancel(Cancellation::user()));
}

#[tokio::test]
async fn cancelled_before_ready_and_failed_start_both_close_commands() {
    for cancel in [true, false] {
        let mut cfg = config();
        if !cancel {
            cfg.context = Some(orchest::run::context::ContextConfig::authorized());
        }
        let (h, mut rx) = AgentRun::start(
            cfg,
            "go".into(),
            Arc::new(Model::default()),
            ToolRegistry::new(),
        );
        if cancel {
            assert!(h.cancel(Cancellation::new(CancelReason::Timeout)));
            assert!(!h.cancel(Cancellation::user()));
        }
        assert!(h.ready().await.is_err());
        while rx.recv().await.is_some() {}
        if cancel {
            assert!(matches!(
                h.outcome(),
                Ok(RunOutcome::Aborted {
                    cancel_reason: Some(CancelReason::Timeout),
                    ..
                })
            ));
        } else {
            assert!(matches!(h.outcome(), Ok(RunOutcome::Failed { .. })));
        }
        assert!(h
            .submit_live(LiveInput::Message("late".into()))
            .await
            .is_err());
    }
}

#[tokio::test]
async fn queued_input_is_not_adopted_if_the_turn_finishes_first() {
    let model = Arc::new(Model::default());
    let (h, mut rx) = AgentRun::start(config(), "go".into(), model.clone(), ToolRegistry::new());
    h.ready().await.unwrap();
    let ticket = h
        .submit_live(LiveInput::Message("late".into()))
        .await
        .unwrap();
    model.release.notify_one();
    while let Some(e) = rx.recv().await {
        assert!(!matches!(e, RuntimeEvent::RunFailed { .. }));
    }
    assert_eq!(ticket.accepted().await, Err(RunControlError::Unconfirmed));
    assert!(matches!(h.outcome(), Ok(RunOutcome::Completed { .. })));
}
