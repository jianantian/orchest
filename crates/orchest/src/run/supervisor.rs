//! SupervisorActor: monitors WorkerActor, implements crash and eligible run-level
//! failure recovery via the supervision tree.

use std::sync::{Arc, Mutex};

use ractor::{Actor, ActorProcessingErr, ActorRef, SupervisionEvent};
use tokio::sync::{mpsc, oneshot, watch};

use crate::events::{FanoutWaveBus, RuntimeEvent};
use crate::model::ModelAdapter;
use crate::session::SessionStore;
use crate::tool::registry::ToolRegistry;

use super::action_arbitration::{ActionArbitrator, DeliveryTicket};
use super::actor::{AgentMsg, AgentRunArgs, ResumeState, WorkerActor};
use super::config::{RunId, SupervisionStrategy};
use super::handle::ChildRunRegistry;
use super::request::RequestBus;
use super::watcher::Watcher;

/// Stop-reason token WorkerActor uses after emitting `RunFailed`.
pub(crate) fn format_run_failed_stop_reason(kind: crate::events::RunFailureKind) -> String {
    match kind {
        crate::events::RunFailureKind::BudgetExceeded => "run_failed:BudgetExceeded".into(),
        crate::events::RunFailureKind::MaxStepsReached => "run_failed:MaxStepsReached".into(),
        crate::events::RunFailureKind::ContextWindowExceeded => {
            "run_failed:ContextWindowExceeded".into()
        }
        crate::events::RunFailureKind::Other => "run_failed:Other".into(),
    }
}

fn parse_run_failed_stop_reason(reason: &str) -> Option<crate::events::RunFailureKind> {
    match reason {
        "run_failed:BudgetExceeded" => Some(crate::events::RunFailureKind::BudgetExceeded),
        "run_failed:MaxStepsReached" => Some(crate::events::RunFailureKind::MaxStepsReached),
        "run_failed:ContextWindowExceeded" => {
            Some(crate::events::RunFailureKind::ContextWindowExceeded)
        }
        "run_failed:Other" => Some(crate::events::RunFailureKind::Other),
        _ => None,
    }
}

/// Budget / max-steps failures are deterministic for the same config and must
/// keep terminal semantics. Tool/hook-driven `Other` failures are restartable.
pub(crate) fn is_restartable_run_failure(kind: crate::events::RunFailureKind) -> bool {
    matches!(kind, crate::events::RunFailureKind::Other)
}

#[allow(dead_code)] // justified: Shutdown reserved for graceful supervisor teardown from RunHandle
pub(crate) enum SupervisorMsg {
    RegisterWatcher(Arc<dyn Watcher>, usize, oneshot::Sender<()>),
    Shutdown,
}

pub(crate) struct SupervisorState {
    strategy: SupervisionStrategy,
    attempts: u32,
    run_id: RunId,
    actor_ref_shared: Arc<Mutex<Option<ActorRef<AgentMsg>>>>,
    ready: Arc<tokio::sync::Notify>,
    event_tx: mpsc::Sender<RuntimeEvent>,
    watchers: Vec<(Arc<dyn Watcher>, usize)>,
    model: Arc<dyn ModelAdapter>,
    registry: ToolRegistry,
    config: crate::run::AgentConfig,
    request_bus: RequestBus,
    child_registry: ChildRunRegistry,
    session_store: Option<Arc<dyn SessionStore>>,
    session_id: Option<String>,
    original_input: Vec<crate::model::ContentBlock>,
    original_initial_messages: Vec<crate::model::Message>,
    original_resume: Option<ResumeState>,
    worker_handle: Option<ractor::concurrency::JoinHandle<()>>,
    arbitrator: std::sync::Arc<ActionArbitrator>,
    cancel: super::cancel::CancelToken,
}

pub(crate) struct SupervisorArgs {
    pub run_id: RunId,
    pub config: crate::run::AgentConfig,
    pub model: Arc<dyn ModelAdapter>,
    pub registry: ToolRegistry,
    pub event_tx: mpsc::Sender<RuntimeEvent>,
    pub request_bus: RequestBus,
    pub child_registry: ChildRunRegistry,
    pub actor_ref_shared: Arc<Mutex<Option<ActorRef<AgentMsg>>>>,
    pub ready: Arc<tokio::sync::Notify>,
    pub worker_args: AgentRunArgs,
    /// Watchers declared at start (`start_with_watchers`); retained for restart.
    pub initial_watchers: Vec<(Arc<dyn Watcher>, usize)>,
    pub arbitrator: std::sync::Arc<ActionArbitrator>,
}

pub(crate) struct SupervisorActor;

impl Actor for SupervisorActor {
    type Msg = SupervisorMsg;
    type State = SupervisorState;
    type Arguments = SupervisorArgs;

    async fn pre_start(
        &self,
        myself: ActorRef<SupervisorMsg>,
        args: SupervisorArgs,
    ) -> Result<SupervisorState, ActorProcessingErr> {
        let session_store = args.config.session_store.clone();
        let session_id = args.config.session_id.clone();
        let original_input = args.worker_args.input.clone();
        let original_initial_messages = args.worker_args.initial_messages.clone();
        let original_resume = args.worker_args.resume.clone();
        let cancel = args.worker_args.cancel.clone();

        let worker = WorkerActor {
            endpoint: args.actor_ref_shared.clone(),
        };
        let (_, worker_handle) =
            Actor::spawn_linked(None, worker, args.worker_args, myself.get_cell()).await?;
        args.ready.notify_waiters();

        Ok(SupervisorState {
            strategy: args.config.supervision_strategy.clone(),
            attempts: 0,
            run_id: args.run_id,
            actor_ref_shared: args.actor_ref_shared,
            ready: args.ready,
            event_tx: args.event_tx,
            watchers: args.initial_watchers,
            model: args.model,
            registry: args.registry,
            config: args.config,
            request_bus: args.request_bus,
            child_registry: args.child_registry,
            session_store,
            session_id,
            original_input,
            original_initial_messages,
            original_resume,
            worker_handle: Some(worker_handle),
            arbitrator: args.arbitrator,
            cancel,
        })
    }

    async fn handle(
        &self,
        myself: ActorRef<SupervisorMsg>,
        msg: SupervisorMsg,
        state: &mut SupervisorState,
    ) -> Result<(), ActorProcessingErr> {
        match msg {
            SupervisorMsg::RegisterWatcher(watcher, capacity, ack) => {
                let index = state.watchers.len();
                state.watchers.push((watcher.clone(), capacity));
                state.arbitrator.register_watcher(index);
                let worker_ref = state
                    .actor_ref_shared
                    .lock()
                    .ok()
                    .and_then(|guard| guard.clone());
                if let Some(aref) = worker_ref {
                    reattach_watcher(&aref, &watcher, capacity, index, &state.arbitrator);
                }
                let _ = ack.send(());
            }
            SupervisorMsg::Shutdown => {
                myself.stop(None);
            }
        }
        Ok(())
    }

    async fn handle_supervisor_evt(
        &self,
        myself: ActorRef<SupervisorMsg>,
        message: SupervisionEvent,
        state: &mut SupervisorState,
    ) -> Result<(), ActorProcessingErr> {
        match message {
            SupervisionEvent::ActorFailed(_who, _err) => {
                maybe_restart_worker(myself, state, RestartCause::ActorCrash).await?;
            }
            SupervisionEvent::ActorTerminated(_who, _state_box, reason) => {
                let restartable = reason
                    .as_deref()
                    .and_then(parse_run_failed_stop_reason)
                    .is_some_and(is_restartable_run_failure);
                if restartable {
                    // Eligible RunFailed: apply the same bounded Restart policy.
                    // Exhaustion leaves the already-emitted RunFailed as the
                    // terminal evidence (no extra RunAborted / restart loop).
                    maybe_restart_worker(myself, state, RestartCause::RunFailed).await?;
                } else {
                    myself.stop(None);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum RestartCause {
    ActorCrash,
    RunFailed,
}

async fn maybe_restart_worker(
    myself: ActorRef<SupervisorMsg>,
    state: &mut SupervisorState,
    cause: RestartCause,
) -> Result<(), ActorProcessingErr> {
    match &state.strategy {
        SupervisionStrategy::Stop => {
            if matches!(cause, RestartCause::ActorCrash) {
                let _ = state
                    .event_tx
                    .send(RuntimeEvent::RunAborted {
                        reason: Some("worker failed (strategy: Stop)".into()),
                        cancel_reason: None,
                    })
                    .await;
            }
            myself.stop(None);
            Ok(())
        }
        // A cancelled run is never restarted.
        SupervisionStrategy::Restart { .. } if state.cancel.is_cancelled() => {
            myself.stop(None);
            Ok(())
        }
        SupervisionStrategy::Restart { max_retries } => {
            let max_retries = *max_retries;
            state.attempts += 1;
            if state.attempts > max_retries {
                if matches!(cause, RestartCause::ActorCrash) {
                    let _ = state
                        .event_tx
                        .send(RuntimeEvent::RunAborted {
                            reason: Some(format!("max retries ({max_retries}) exceeded")),
                            cancel_reason: None,
                        })
                        .await;
                }
                myself.stop(None);
                return Ok(());
            }

            if let Ok(mut slot) = state.actor_ref_shared.lock() {
                *slot = None;
            }
            let _ = state
                .event_tx
                .send(RuntimeEvent::RunRestarted {
                    attempt: state.attempts,
                })
                .await;

            state
                .config
                .input_gate
                .restarts
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let new_args = build_restart_args(state).await;

            let worker = WorkerActor {
                endpoint: state.actor_ref_shared.clone(),
            };
            let (worker_ref, worker_handle) =
                Actor::spawn_linked(None, worker, new_args, myself.get_cell()).await?;
            state.ready.notify_waiters();
            state.worker_handle = Some(worker_handle);

            for (index, (watcher, capacity)) in state.watchers.iter().enumerate() {
                state.arbitrator.register_watcher(index);
                reattach_watcher(&worker_ref, watcher, *capacity, index, &state.arbitrator);
            }
            Ok(())
        }
    }
}

fn reattach_watcher(
    worker_ref: &ActorRef<AgentMsg>,
    watcher: &Arc<dyn Watcher>,
    capacity: usize,
    watcher_index: usize,
    arbitrator: &Arc<ActionArbitrator>,
) {
    let (tx, rx) = mpsc::channel(capacity);
    let _ = worker_ref.cast(AgentMsg::SubscribeWatcher {
        tx,
        wave_bus: Arc::clone(arbitrator) as Arc<dyn FanoutWaveBus>,
        watcher_index,
    });
    spawn_watcher_processor(
        rx,
        Arc::clone(watcher),
        watcher_index,
        Arc::clone(arbitrator),
    );
}

/// Drive a watcher from an already-subscribed (or pre-wired) event receiver.
///
/// Actions are submitted to [`ActionArbitrator`] so multi-watcher outcomes for
/// the same fan-out wave are gated and resolved deterministically (SB-7).
fn spawn_watcher_processor(
    mut rx: mpsc::Receiver<RuntimeEvent>,
    watcher: Arc<dyn Watcher>,
    watcher_index: usize,
    arbitrator: Arc<ActionArbitrator>,
) {
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            let ticket = arbitrator.take_ticket(watcher_index);
            let action = watcher.on_event(&event).await;
            match ticket {
                DeliveryTicket::Wave(seq) => {
                    arbitrator.submit_wave(seq, watcher_index, action).await;
                }
                DeliveryTicket::Signal => {
                    arbitrator.submit_signal(watcher_index, action).await;
                }
            }
        }
    });
}

/// Inputs for [`spawn_supervised`].
pub(crate) struct SpawnSupervised {
    pub run_id: RunId,
    pub args: AgentRunArgs,
    pub request_bus: RequestBus,
    pub child_registry: ChildRunRegistry,
    pub event_rx: mpsc::Receiver<RuntimeEvent>,
    pub initial_watchers: Vec<(Arc<dyn Watcher>, usize)>,
}

/// Spawn a supervised run. `initial_watchers` are wired into the worker's
/// subscriber list before the first emit (`RunStarted`), so observation is
/// deterministic from that boundary. Capacities must already be validated
/// (`> 0`) by the public start-with-watchers entry point.
pub(crate) fn spawn_supervised(
    spawn: SpawnSupervised,
) -> (super::handle::RunHandle, super::EventReceiver) {
    let SpawnSupervised {
        run_id,
        mut args,
        request_bus,
        child_registry,
        event_rx,
        initial_watchers,
    } = spawn;
    let actor_ref_shared: Arc<Mutex<Option<ActorRef<AgentMsg>>>> = Arc::new(Mutex::new(None));
    let ready = Arc::new(tokio::sync::Notify::new());

    let supervisor_ref_shared: Arc<Mutex<Option<ActorRef<SupervisorMsg>>>> =
        Arc::new(Mutex::new(None));
    let supervisor_ref_for_handle = supervisor_ref_shared.clone();
    let ready_for_supervisor_ref = ready.clone();

    let arbitrator = ActionArbitrator::new(Arc::clone(&actor_ref_shared), args.cancel.clone());
    let mut initial_event_subs = Vec::with_capacity(initial_watchers.len());
    for (index, (watcher, capacity)) in initial_watchers.iter().enumerate() {
        let (tx, rx) = mpsc::channel(*capacity);
        initial_event_subs.push(tx);
        arbitrator.register_watcher(index);
        spawn_watcher_processor(rx, Arc::clone(watcher), index, Arc::clone(&arbitrator));
    }
    args.initial_event_subs = initial_event_subs;
    let args_cancel = args.cancel.clone();
    let capabilities = args.config.capabilities();
    let (final_tx, result) = watch::channel(None);
    let (event_rx, delivery_stats) = super::delivery::spawn_relay(
        final_tx,
        event_rx,
        args.config.runtime.event_channel_capacity,
        args.config.runtime.event_sink.clone(),
    );
    args.watcher_wave_bus = Some(Arc::clone(&arbitrator) as Arc<dyn FanoutWaveBus>);

    // Fresh starts may share a cloned host configuration. Give each run
    // its own lease slot before the worker and supervisor clone it. A
    // pre-acquired SDK or resume lease already belongs to this run.
    if args.config.session_writer.get().is_none() {
        args.config.session_writer = Default::default();
    }
    args.config.input_gate = Default::default();
    let endpoint = super::actor::SessionBinding::from_config(&args.config).map(|binding| {
        super::input::Endpoint {
            binding,
            writer: Arc::downgrade(&args.config.session_writer),
        }
    });
    let sup_args = SupervisorArgs {
        run_id,
        config: args.config.clone(),
        model: args.model.clone(),
        registry: args.registry.clone(),
        event_tx: args.event_tx.clone(),
        request_bus: request_bus.clone(),
        child_registry: child_registry.clone(),
        actor_ref_shared: actor_ref_shared.clone(),
        ready: ready.clone(),
        worker_args: args,
        initial_watchers,
        arbitrator,
    };

    let (task_done, task_completion) = watch::channel(());
    let actor_join = tokio::spawn(async move {
        let _done = task_done;
        let Ok((sup_ref, sup_handle)) = Actor::spawn(None, SupervisorActor, sup_args).await else {
            // Dropping task_done wakes control waiters. The relay reports
            // Missing unless a root event established an outcome.
            return;
        };
        if let Ok(mut guard) = supervisor_ref_shared.lock() {
            *guard = Some(sup_ref);
        }
        ready_for_supervisor_ref.notify_waiters();
        let _ = sup_handle.await;
    });

    let cancel = args_cancel;
    let handle = super::handle::RunHandle {
        endpoint,
        run_id,
        cancel,
        capabilities,
        delivery_stats,
        actor_ref: actor_ref_shared,
        ready,
        actor_join,
        task_done: task_completion,
        result,
        request_bus,
        child_registry,
        supervisor_ref: supervisor_ref_for_handle,
    };
    (handle, event_rx)
}

async fn build_restart_args(state: &SupervisorState) -> AgentRunArgs {
    let stored = match (&state.session_store, &state.session_id) {
        (Some(store), Some(session_id)) => {
            let binding = super::actor::SessionBinding {
                store: Arc::clone(store),
                session_id: session_id.clone(),
                policy: state.config.checkpoint_policy,
                gate: state.config.input_gate.clone(),
            };
            super::load_session_log(&binding).await.ok()
        }
        _ => None,
    };
    // A stored log already holds the original input (and any resume input),
    // so the restarted worker continues it without adding a turn.
    let resume = match stored {
        Some(log) => Some(ResumeState {
            log,
            input: None,
            explicit: false,
        }),
        // A restart may never reuse a pre-dispatch observation after losing
        // access to the authoritative log.
        None => state.original_resume.clone().map(|mut r| {
            r.explicit = false;
            r
        }),
    };

    AgentRunArgs {
        run_id: state.run_id,
        config: state.config.clone(),
        input: state.original_input.clone(),
        model: state.model.clone(),
        registry: state.registry.clone(),
        event_tx: state.event_tx.clone(),
        request_bus: state.request_bus.clone(),
        child_registry: state.child_registry.clone(),
        resume,
        initial_messages: state.original_initial_messages.clone(),
        // Restart reattaches via `reattach_watcher` / Subscribe, not pre-wiring.
        initial_event_subs: vec![],
        watcher_wave_bus: None,
        cancel: state.cancel.clone(),
    }
}
