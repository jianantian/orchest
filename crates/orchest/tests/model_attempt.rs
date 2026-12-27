//! Downstream host adapter, including runs with no Session or evidence store.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orchest::{
    events::RuntimeEvent,
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, StopReason, StreamEvent, TokenUsage,
    },
    run::{
        AgentConfig, AgentRun, AttemptPurpose, BackoffStrategy, ModelAttempt, RetryPolicy,
        RunOutcome,
    },
    tool::{registry::ToolRegistry, ToolDef},
};
use tokio::sync::{mpsc, Notify};

#[derive(Clone, Copy)]
enum Behavior {
    Refuse,
    Retry,
    Unconfirmed,
    Pending,
}

struct Host {
    behavior: Behavior,
    attempts: Mutex<Vec<ModelAttempt>>,
    sent: Notify,
}

#[async_trait]
impl ModelAdapter for Host {
    fn provider_name(&self) -> &str {
        "fixture"
    }
    fn model_name(&self) -> &str {
        "host"
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::default()
    }

    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let attempt = ModelAttempt::current().unwrap();
        self.attempts.lock().unwrap().push(attempt);
        tokio::task::yield_now().await;
        assert_eq!(ModelAttempt::current(), Some(attempt));
        if matches!(self.behavior, Behavior::Refuse) {
            return Err(ModelError::internal("refused", "limit_reached"));
        }
        self.sent.notify_one();
        match self.behavior {
            Behavior::Retry if attempt.ordinal == 0 => {
                Err(ModelError::internal("timeout", "timeout"))
            }
            Behavior::Unconfirmed => Err(ModelError::internal("unconfirmed", "usage_unconfirmed")),
            Behavior::Pending => std::future::pending().await,
            _ => Ok(ModelResponse {
                content: vec![ContentBlock::Text("done".into())],
                usage: TokenUsage {
                    input_tokens: 12,
                    ..Default::default()
                },
                stop_reason: StopReason::EndTurn,
                option_adjustments: vec![],
            }),
        }
    }
}

async fn run(behavior: Behavior) -> Vec<ModelAttempt> {
    let host = Arc::new(Host {
        behavior,
        attempts: Mutex::default(),
        sent: Notify::new(),
    });
    let config = AgentConfig::builder("host", "fixture")
        .retry_policy(RetryPolicy {
            max_retries: 1,
            backoff: BackoffStrategy::Fixed(Duration::ZERO),
        })
        .build()
        .unwrap();
    let (handle, mut events) =
        AgentRun::start(config, "go".into(), host.clone(), ToolRegistry::new());
    let mut started = None;
    let mut completed = 0;
    loop {
        tokio::select! {
            () = host.sent.notified(), if matches!(behavior,Behavior::Pending) => handle.abort(),
            event = events.recv() => match event {
                Some(RuntimeEvent::RunStarted { run_id }) => started = Some(run_id),
                Some(RuntimeEvent::ModelCallCompleted { tokens, .. }) => {
                    assert_eq!(tokens.input_tokens,12);
                    assert!(tokens.cost_usd.is_none());
                    completed += 1;
                },
                None => break,
                _ => {}
            }
        }
    }
    let result = handle.outcome().unwrap();
    let attempts = host.attempts.lock().unwrap().clone();
    assert_eq!(ModelAttempt::current(), None);
    for (i, attempt) in attempts.iter().enumerate() {
        assert_eq!(Some(attempt.run_id), started);
        assert_eq!(attempt.purpose, AttemptPurpose::AgentStep);
        assert_eq!(attempt.step, attempts[0].step);
        assert_eq!(attempt.ordinal as usize, i);
    }
    assert_eq!(
        attempts.len(),
        if matches!(behavior, Behavior::Retry) {
            2
        } else {
            1
        }
    );
    assert_eq!(completed, usize::from(matches!(behavior, Behavior::Retry)));
    match behavior {
        Behavior::Retry => {
            assert!(matches!(result, RunOutcome::Completed { .. }));
            assert_ne!(attempts[0].attempt_id, attempts[1].attempt_id);
        }
        Behavior::Pending => assert!(matches!(result, RunOutcome::Aborted { .. })),
        _ => assert!(matches!(result, RunOutcome::Failed { .. })),
    }
    attempts
}

#[tokio::test]
async fn adapter_identity_follows_attempts_across_concurrent_runs() {
    let (a, b) = tokio::join!(run(Behavior::Retry), run(Behavior::Retry));
    assert_ne!(a[0].run_id, b[0].run_id);
    assert!(a
        .iter()
        .all(|x| b.iter().all(|y| x.attempt_id != y.attempt_id)));
}

#[tokio::test]
async fn admission_refusal_unconfirmed_usage_and_cancellation_do_not_replay() {
    tokio::time::timeout(Duration::from_secs(10), async {
        run(Behavior::Refuse).await;
        run(Behavior::Unconfirmed).await;
        run(Behavior::Pending).await;
    })
    .await
    .unwrap();
}

#[cfg(all(feature = "session-evidence", feature = "sqlite-session"))]
#[path = "model_attempt/attribution.rs"]
mod attribution;

#[path = "model_attempt/receipts.rs"]
mod receipts;
