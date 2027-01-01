//! Exercise public controls with a separate connection consuming committed results.
use super::*;
use async_trait::async_trait;
use orchest::{
    model::{
        Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse, RequestOptions, Role,
        StreamEvent, TokenUsage,
    },
    run::{AgentConfig, AgentRun, CancelReason, Cancellation, RunOutcome},
    session::{
        input::{Mode, State, Status, Submission},
        inspection::{inspect_session, Observation},
    },
    tool::{registry::ToolRegistry, ToolDef},
};
use std::{
    future::Future,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
use tokio::sync::{mpsc, oneshot, Notify};

// Full inspection requires each dispatched tool to belong to an open step.
const STEP_WIDTH: u64 = WIDTH + 4;
pub fn turn_with_steps(n: u64, bytes: usize) -> Vec<SessionEvent> {
    let mut events = Vec::with_capacity(STEP_WIDTH as usize);
    let mut step = 0;
    for event in turn(n, bytes) {
        if matches!(event.kind, K::AssistantMessage { .. }) {
            step += 1;
            events.push(K::StepStarted { step });
        }
        let end = matches!(event.kind, K::ToolResult { .. })
            || (step == 2 && matches!(event.kind, K::AssistantMessage { .. }));
        events.push(event.kind);
        if end {
            events.push(K::StepEnded {
                step,
                budget_used: Default::default(),
            });
        }
    }
    assert_eq!(events.len() as u64, STEP_WIDTH);
    events
        .into_iter()
        .enumerate()
        .map(|(i, kind)| {
            let seq = (n - 1) * STEP_WIDTH + i as u64 + 1;
            SessionEvent {
                seq,
                timestamp_ms: seq,
                kind,
            }
        })
        .collect()
}

#[derive(Default)]
struct Model {
    resume: bool,
    entered: Notify,
    calls: AtomicUsize,
}

#[async_trait]
impl ModelAdapter for Model {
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
        assert_eq!(self.calls.fetch_add(1, Ordering::SeqCst), 0);
        let count = |needle: &str| {
            messages
                .iter()
                .flat_map(|m| &m.content)
                .filter(|b| matches!(b, ContentBlock::Text(s) if s == needle))
                .count()
        };
        assert!(messages
            .iter()
            .flat_map(|m| &m.content)
            .all(|block| !matches!(
                block,
                ContentBlock::ToolResult { .. } | ContentBlock::ToolUse { .. }
            )));
        assert_eq!(count("brief"), 1);
        assert_eq!(count("lookup"), 0);
        assert_eq!(count("edit"), 0);
        assert_eq!(count("later"), usize::from(self.resume));
        if !self.resume {
            assert_eq!(count("start"), 1);
            self.entered.notify_one();
            return std::future::pending().await;
        }
        Ok(ModelResponse {
            content: vec![ContentBlock::Text("done".into())],
            usage: TokenUsage::default(),
            stop_reason: StopReason::EndTurn,
            option_adjustments: vec![],
        })
    }
}

// Start the operation at reader launch. Connection setup and final drain are untimed.
async fn measure<F: Future>(policy: &str, q: &ResultQuery, op: F) -> (F::Output, usize) {
    if policy == "idle" {
        return (op.await, 0);
    }
    assert!(matches!(policy, "once" | "poll"));
    let repeat = policy == "poll";
    let mut query = q.clone();
    let (started, ready) = oneshot::channel();
    let (stop, mut stopped) = oneshot::channel();
    let worker = std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let reader = Store::open_reader(DB.into()).await.unwrap();
                started.send(()).unwrap();
                let mut reads = 0;
                loop {
                    let page = read_results(&reader, &query).await.unwrap();
                    assert_eq!(page.address, query.address);
                    assert!(page.through >= query.after);
                    query.after = page.through;
                    reads += 1;
                    if !repeat
                        || !matches!(stopped.try_recv(), Err(oneshot::error::TryRecvError::Empty))
                    {
                        return reads;
                    }
                }
            })
    });
    ready.await.unwrap();
    let result = op.await;
    let _ = stop.send(());
    (
        result,
        tokio::task::spawn_blocking(move || worker.join().unwrap())
            .await
            .unwrap(),
    )
}

async fn status(store: &Store, q: &ResultQuery, id: &str) -> Status {
    request(store, ID, Some(&q.address), Command::Query(id.into()))
        .await
        .unwrap()
        .status
        .unwrap()
}

async fn compact(store: &Store, seq: u64) {
    let _lease = store.acquire_writer(ID).await.unwrap().unwrap();
    store
        .append(
            ID,
            &[SessionEvent {
                seq,
                timestamp_ms: seq,
                kind: K::Compacted {
                    messages: vec![Message {
                        role: Role::User,
                        content: vec![ContentBlock::Text("brief".into())],
                    }],
                },
            }],
        )
        .await
        .unwrap();
    store.flush(ID).await.unwrap();
}

pub async fn run(phase: &str, policy: &str, turns: u64, mut q: ResultQuery) {
    assert!(matches!(phase, "cancel" | "resume"));
    let resume = phase == "resume";
    let store = Arc::new(Store::open(DB).unwrap());
    let (observed, previous_edit, previous_later): (Observation, Option<Status>, Option<Status>) =
        if resume {
            serde_json::from_slice(&fs::read("checkpoint.json").unwrap()).unwrap()
        } else {
            compact(&store, turns * STEP_WIDTH + 1).await;
            (
                inspect_session(&*store, ID)
                    .await
                    .unwrap()
                    .observation
                    .unwrap(),
                None,
                None,
            )
        };
    q.after = observed.seq;
    let mut cfg = AgentConfig::builder("test", "mock/mock")
        .max_steps(12)
        .session_store(store.clone(), ID)
        .build()
        .unwrap();
    cfg.resume_condition = Some(observed);
    let model = Arc::new(Model {
        resume,
        ..Default::default()
    });
    let report = if !resume {
        let (h, mut events) =
            AgentRun::resume_with_input(cfg, "start".into(), model.clone(), ToolRegistry::new())
                .await
                .unwrap();
        h.ready().await.unwrap();
        tokio::select! {
            _ = model.entered.notified() => (),
            _ = async { while events.recv().await.is_some() {} } => panic!("model did not start"),
        }
        let r = h.reliable_input(None, Command::Inspect).await.unwrap();
        assert_eq!(r.address, q.address);
        let work = r.active.unwrap();
        let ((later_us, edit_us, cancel_us), reads) = measure(policy, &q, async {
            let submit = |id: &str, mode| {
                h.reliable_input(
                    Some(&q.address),
                    Command::Submit(Submission {
                        id: id.into(),
                        mode,
                        role: Role::User,
                        content: vec![ContentBlock::Text(id.into())],
                    }),
                )
            };
            let start = Instant::now();
            let later = submit("later", Mode::FollowUp).await.unwrap();
            let later_us = start.elapsed().as_micros();
            let start = Instant::now();
            let edit = submit("edit", Mode::Correction { work }).await.unwrap();
            let edit_us = start.elapsed().as_micros();
            for receipt in [later, edit] {
                assert!(!receipt.pending);
                assert_eq!(receipt.durable, Some(receipt.observed));
                assert_eq!(receipt.status.unwrap().state, State::Accepted);
            }
            let start = Instant::now();
            assert!(h.cancel(Cancellation::user()));
            while events.recv().await.is_some() {}
            let outcome = h.outcome().unwrap();
            let cancel_us = start.elapsed().as_micros();
            assert!(matches!(
                outcome,
                RunOutcome::Aborted {
                    cancel_reason: Some(CancelReason::User),
                    ..
                }
            ));
            (later_us, edit_us, cancel_us)
        })
        .await;
        h.wait().await;
        let edit = status(&store, &q, "edit").await;
        let later = status(&store, &q, "later").await;
        assert_eq!(edit.state, State::Cancelled);
        assert_eq!(edit.work, Some(work));
        assert_eq!(edit.included, None);
        assert_eq!(later.state, State::Accepted);
        assert_eq!(later.included, None);
        let page = read_results(&*store, &q).await.unwrap();
        assert_eq!(page.results.len(), 1);
        let result = &page.results[0];
        assert_eq!(result.work_seq, Some(work));
        assert_eq!(edit.terminal, Some(result.seq));
        assert!(matches!(
            result.outcome,
            ResultOutcome::Aborted {
                cancel_reason: Some(CancelReason::User),
                ..
            }
        ));
        let checkpoint = inspect_session(&*store, ID)
            .await
            .unwrap()
            .observation
            .unwrap();
        assert_eq!(checkpoint.seq, page.through);
        fs::write(
            "checkpoint.json",
            serde_json::to_vec(&(checkpoint, edit, later)).unwrap(),
        )
        .unwrap();
        json!({"later_us":later_us,"edit_us":edit_us,"cancel_us":cancel_us,"reads":reads})
    } else {
        let (resume_us, reads) = measure(policy, &q, async {
            let start = Instant::now();
            let (h, mut events) = AgentRun::resume(cfg, model.clone(), ToolRegistry::new())
                .await
                .unwrap();
            while events.recv().await.is_some() {}
            let outcome = h.outcome().unwrap();
            let elapsed = start.elapsed().as_micros();
            let RunOutcome::Completed {
                output,
                stop_reason,
            } = outcome
            else {
                panic!("follow-up did not complete");
            };
            assert_eq!(output, "done");
            assert_eq!(stop_reason, StopReason::EndTurn);
            h.wait().await;
            elapsed
        })
        .await;
        assert_eq!(status(&store, &q, "edit").await, previous_edit.unwrap());
        let later = status(&store, &q, "later").await;
        assert_eq!(later.accepted, previous_later.unwrap().accepted);
        assert_eq!(later.state, State::Completed);
        assert!(later.included.unwrap() > q.after);
        let page = read_results(&*store, &q).await.unwrap();
        assert_eq!(page.results.len(), 1);
        let result = &page.results[0];
        assert_eq!(later.terminal, Some(result.seq));
        assert_eq!(later.work, result.work_seq);
        let ResultOutcome::Completed {
            output,
            stop_reason,
        } = &result.outcome
        else {
            panic!("missing committed follow-up");
        };
        assert_eq!(output, "done");
        assert_eq!(*stop_reason, StopReason::EndTurn);
        q.after = page.through;
        assert!(read_results(&*store, &q).await.unwrap().results.is_empty());
        json!({"resume_us":resume_us,"reads":reads})
    };
    assert_eq!(model.calls.load(Ordering::SeqCst), 1);
    println!("{report}");
}
