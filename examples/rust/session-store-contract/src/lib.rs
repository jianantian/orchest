//! Assertions for integration tests only. Use a fresh disposable store per
//! check. Checks create and delete sessions and panic on contract violations.
//! Independent handles must address the same backend and authorization scope.
use async_trait::async_trait;
use orchest::{
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, Role, StopReason, StreamEvent, TokenUsage,
    },
    run::{AgentConfig, AgentRun, RunOutcome},
    session::{
        input::{request, Address, Command, InputError, Mode, State, Submission},
        inspection::{inspect_session, CallState, Observation},
        SessionError, SessionEventKind as K, SessionLog, SessionMeta, SessionStore,
    },
    tool::{registry::ToolRegistry, ToolDef},
};
use std::{sync::Arc, time::Duration};
use tokio::{sync::mpsc, time::timeout};

pub type Check<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
const ID: &str = "contract-primary";

async fn seed(store: &dyn SessionStore, id: &str) -> Check<SessionLog> {
    assert!(
        store.get_meta(id).await?.is_none(),
        "use an empty test store"
    );
    assert!(store.read(id, 1).await?.is_empty());
    let meta = SessionMeta::new(id, "host");
    store.put_meta(&meta).await?;
    let mut log = SessionLog::new();
    log.append(K::RunStarted {
        run_id: Default::default(),
        agent_name: "host".into(),
    });
    store.append(id, log.events()).await?;
    store.flush(id).await?;
    assert_eq!(store.get_meta(id).await?, Some(meta));
    Ok(log)
}

/// Base contract, including rejection of a valid prefix followed by a gap.
pub async fn check_log(store: &dyn SessionStore) -> Check {
    let mut log = seed(store, ID).await?;
    let other = seed(store, "contract-other").await?;
    log.append(K::UserMessage {
        content: vec![ContentBlock::Text("hello".into())],
    });
    log.append(K::StepStarted { step: 1 });
    let batch = &log.events()[1..];
    let mut gap = batch.to_vec();
    gap[1].seq += 1;
    assert!(matches!(
        store.append(ID, &gap).await,
        Err(SessionError::SequenceConflict {
            expected: 3,
            found: 4
        })
    ));
    assert_eq!(store.read(ID, 1).await?, &log.events()[..1]);
    store.append(ID, batch).await?;
    store.flush(ID).await?;
    assert!(matches!(
        store.append(ID, batch).await,
        Err(SessionError::SequenceConflict {
            expected: 4,
            found: 2
        })
    ));
    assert_eq!(store.read(ID, 2).await?, batch);
    assert_eq!(store.read_event(ID, 2).await?.as_ref(), batch.first());
    assert!(store.read_event(ID, 4).await?.is_none());
    assert!(store.list().await?.iter().any(|v| v == ID));
    store.delete(ID).await?;
    store.delete(ID).await?;
    assert!(store.get_meta(ID).await?.is_none());
    assert!(store.read(ID, 1).await?.is_empty());
    assert!(!store.list().await?.iter().any(|v| v == ID));
    assert_eq!(store.read("contract-other", 1).await?, other.events());
    Ok(())
}

struct ProbeModel(std::sync::atomic::AtomicUsize);
#[async_trait]
impl ModelAdapter for ProbeModel {
    fn provider_name(&self) -> &str {
        "contract"
    }
    fn model_name(&self) -> &str {
        "contract"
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
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(ModelResponse {
            content: vec![ContentBlock::Text("done".into())],
            stop_reason: StopReason::EndTurn,
            usage: TokenUsage::default(),
            option_adjustments: vec![],
        })
    }
}
async fn check_resume(
    store: Arc<dyn SessionStore>,
    condition: Observation,
    current: bool,
) -> Check {
    let before = store.read(ID, 1).await?;
    let mut cfg =
        AgentConfig::new("host", Default::default()).with_session_store(store.clone(), ID);
    cfg.resume_condition = Some(condition);
    let model = Arc::new(ProbeModel(Default::default()));
    let result = AgentRun::resume(cfg, model.clone(), ToolRegistry::new()).await;
    if current {
        let (handle, mut stream) = result?;
        timeout(Duration::from_secs(10), async {
            while stream.recv().await.is_some() {}
            assert!(matches!(handle.outcome(), Ok(RunOutcome::Completed { .. })));
            handle.wait().await;
        })
        .await?;
    } else {
        assert!(matches!(result, Err(SessionError::StaleObservation)));
        assert_eq!(store.read(ID, 1).await?, before);
    }
    assert_eq!(
        model.0.load(std::sync::atomic::Ordering::SeqCst),
        usize::from(current)
    );
    Ok(())
}

/// Exercise actual conditional resume, including ABA after deletion and reuse.
pub async fn check_guarded(first: Arc<dyn SessionStore>, second: Arc<dyn SessionStore>) -> Check {
    let mut log = seed(&*first, ID).await?;
    let lease = first
        .acquire_writer(ID)
        .await?
        .ok_or("writer lease required")?;
    assert!(matches!(
        timeout(Duration::from_secs(3), second.acquire_writer(ID)).await?,
        Err(SessionError::WriterConflict(_))
    ));
    let reader = first.guarded_reader().ok_or("guarded snapshot required")?;
    let old = inspect_session(reader, ID)
        .await?
        .observation
        .ok_or("instance missing")?;
    assert_eq!(old.seq, 1);
    log.append(K::UserMessage {
        content: vec![ContentBlock::Text("next".into())],
    });
    first.append(ID, &log.events()[1..]).await?;
    first.flush(ID).await?;
    drop(lease);
    let next = inspect_session(second.guarded_reader().ok_or("reader missing")?, ID)
        .await?
        .observation
        .ok_or("instance missing")?;
    assert_eq!(
        next,
        Observation {
            seq: 2,
            ..old.clone()
        }
    );
    check_resume(second.clone(), old.clone(), false).await?;
    first.delete(ID).await?;
    seed(&*first, ID).await?;
    let new = inspect_session(reader, ID)
        .await?
        .observation
        .ok_or("instance missing")?;
    assert_eq!(new.seq, old.seq);
    assert_ne!(new.instance, old.instance);
    check_resume(second.clone(), old, false).await?;
    check_resume(second, new, true).await
}

fn submit(text: &str) -> Command {
    Command::Submit(Submission {
        id: "input-1".into(),
        mode: Mode::FollowUp,
        role: Role::User,
        content: vec![ContentBlock::Text(text.into())],
    })
}

/// No implicit downgrade from durable receipts to ordinary append.
pub async fn check_unsupported(store: &dyn SessionStore) -> Check {
    let log = seed(store, ID).await?;
    assert!(!store.reliable_inputs());
    for cmd in [Command::Inspect, submit("text")] {
        assert_eq!(
            request(store, ID, None, cmd).await.err(),
            Some(InputError::Unsupported)
        );
    }
    assert_eq!(store.read(ID, 1).await?, log.events());
    Ok(())
}

/// Require durable input semantics across handles, including deletion exclusion.
pub async fn check_reliable(first: &dyn SessionStore, second: &dyn SessionStore) -> Check {
    seed(first, ID).await?;
    let address = request(first, ID, None, Command::Inspect).await?.address;
    let lease = first
        .acquire_writer(ID)
        .await?
        .ok_or("writer lease required")?;
    let send = |v| request(second, ID, Some(&address), submit(v));
    assert_eq!(
        timeout(Duration::from_secs(3), send("text")).await?.err(),
        Some(InputError::Busy)
    );
    assert!(matches!(
        timeout(Duration::from_secs(3), second.delete(ID)).await?,
        Err(SessionError::WriterConflict(_))
    ));
    drop(lease);
    let receipt = send("text").await?;
    assert_eq!(receipt.durable, Some(2));
    assert_eq!(
        receipt.status.as_ref().map(|s| s.state),
        Some(State::Accepted)
    );
    let retry = request(first, ID, Some(&address), submit("text")).await?;
    assert_eq!(retry.status, receipt.status);
    assert_eq!(send("changed").await.err(), Some(InputError::Conflict));
    assert_eq!(second.read(ID, 1).await?.len(), 2);
    first.delete(ID).await?;
    seed(first, ID).await?;
    assert_eq!(send("text").await.err(), Some(InputError::Stale));
    assert_eq!(first.read(ID, 1).await?.len(), 1);
    Ok(())
}

/// In a child process, persist an input and an unsettled dispatch. Save the
/// address outside the store, then exit without dropping the returned lease.
pub async fn stage_crash(store: &dyn SessionStore) -> Check<(Address, Arc<dyn Send + Sync>)> {
    seed(store, ID).await?;
    let address = request(store, ID, None, Command::Inspect).await?.address;
    let receipt = request(store, ID, Some(&address), submit("text")).await?;
    assert_eq!(receipt.durable, Some(2));
    let lease = store
        .acquire_writer(ID)
        .await?
        .ok_or("writer lease required")?;
    let mut log = SessionLog::from_events(store.read(ID, 1).await?)?;
    log.append(K::StepStarted { step: 1 });
    log.append(K::AssistantMessage {
        content: vec![ContentBlock::ToolUse {
            id: "write-1".into(),
            name: "write".into(),
            input: Default::default(),
        }],
    });
    log.append(K::ToolDispatched {
        tool_use_id: "write-1".into(),
        tool_name: "write".into(),
        args_summary: Default::default(),
    });
    store.append(ID, log.unpersisted()).await?;
    store.flush(ID).await?;
    Ok((address, lease))
}

/// In the parent process, verify the original durable prefix without a model
/// or tool. A dispatched call with no result still requires reconciliation.
pub async fn check_reopened(store: &dyn SessionStore, address: &Address) -> Check {
    let before = store.read(ID, 1).await?;
    assert_eq!(before.len(), 5);
    let retry = request(store, ID, Some(address), submit("text")).await?;
    assert_eq!(retry.durable, Some(5));
    assert_eq!(retry.status.ok_or("lost receipt")?.accepted, 2);
    let report = inspect_session(store.guarded_reader().ok_or("missing reader")?, ID).await?;
    assert_eq!(report.calls.len(), 1);
    let call = &report.calls[0];
    assert_eq!(call.id, "write-1");
    assert_eq!(call.state, CallState::Dispatched);
    assert_eq!(call.dispatch_seq, Some(5));
    assert!(call.result_seq.is_none() && report.terminal.is_none());
    let log = SessionLog::from_events(before.clone())?;
    assert_eq!(log.dispatched_but_unsettled().len(), 1);
    assert_eq!(store.read(ID, 1).await?, before);
    Ok(())
}
