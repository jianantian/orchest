//! WorkerActor: Ractor-based agent run actor (mode B: self-message step).

mod completion;
mod response;
mod result;
mod turn;
use super::{AttemptPurpose, ModelAttempt};
use completion::BatchCompletion;
use response::ResponseGuard;

#[cfg(feature = "session-evidence")]
use crate::session::evidence::{
    AttemptObservation, AttemptOutcome, CompactionObservation, EvidenceField, EvidenceKind,
    HookDisposition, LocalDecision, RunEvidence,
};
use std::collections::{HashMap, HashSet};

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::stream::{FuturesUnordered, StreamExt};
use ractor::{Actor, ActorProcessingErr, ActorRef};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tracing::Instrument;

use crate::budget::{BudgetConfig, BudgetGuard};
use crate::events::{ApprovalContext, EventSink, FanoutWaveBus, RunFailureKind, RuntimeEvent};
use crate::model::{ContentBlock, Message, ModelAdapter, ModelResponse, Role, StopReason};
use crate::session::{
    summarize_args, CheckpointPolicy, SessionError, SessionEventKind, SessionLog, SessionMeta,
    SessionStore,
};
use crate::skill::disclosure::{with_disclosure_block, SkillSummary};
use crate::telemetry;
use crate::tool::code_exec::CodeExecutionMcpServer;
use crate::tool::registry::ToolRegistry;
use crate::tool::search::SearchToolsTool;
use crate::tool::{
    grant_key, ErrorKind, PermissionCall, PermissionDecision, RetryHint, Tool, ToolCall,
    ToolContext, ToolDef, ToolError, ToolExecutionMode, ToolMetadata, ToolOutput, ToolParallelism,
    ToolSource, PERMISSION_DENIED,
};

use super::cancel::{CancelToken, Cancellation};
use super::compaction::{self, Rejection};
use super::config::{AgentConfig, RunId, SkillDisclosure, ToolExecutionPolicy};
use super::context_budget::ContextBudget;
use super::handle::ChildRunRegistry;
use super::helpers::{append_searched_tool_defs, connect_mcp_servers, truncate_output};
use super::process::PROCESS_TERMINATION_TIMEOUT;
use super::request::{
    ApprovalScope, PendingRequest, RequestBus, RequestDecision, RequestId, RequestKind,
    RequestResolution, RequestResponse, RequestTarget,
};
use super::skills::register_skills;
use super::tool_exec::{poll_async_job, tool_error_result, tool_skipped_by_hook_result};
use super::webhook::{start_webhook_server, WebhookRuntime};

const TOOL_RETRY_MAX_ATTEMPTS: u32 = 3;
const TOOL_RETRY_BASE_DELAY: Duration = Duration::from_millis(10);

// ── Message enum ─────────────────────────────────────────────────────────────

pub(crate) enum AgentMsg {
    RunStep,
    Subscribe(mpsc::Sender<RuntimeEvent>),
    /// Watcher secondary with arbitration wave bus (SB-7).
    SubscribeWatcher {
        tx: mpsc::Sender<RuntimeEvent>,
        wave_bus: std::sync::Arc<dyn FanoutWaveBus>,
        watcher_index: usize,
    },
    Input(super::LiveInput, Option<tokio::sync::oneshot::Sender<()>>),
    Instruction {
        key: String,
        text: Option<String>,
    },
    /// Wakes the worker after its cancel token was set.
    Cancel,
}

// ── Run state ─────────────────────────────────────────────────────────────────

pub(crate) struct AgentRunState {
    result_validator: Option<jsonschema::Validator>,
    pub run_id: RunId,
    pub config: AgentConfig,
    pub model: Arc<dyn ModelAdapter>,
    pub unfiltered_registry: ToolRegistry,
    pub registry: ToolRegistry,
    /// Execution state: the conversation and step counter are projections of
    /// this log, and every change to them is recorded here first.
    pub log: SessionLog,
    /// Where `log` is persisted. Captured at start so a handoff to a config
    /// without a store keeps writing to the same session.
    pub session: Option<SessionBinding>,
    #[cfg(feature = "session-evidence")]
    evidence: Option<RunEvidence>,
    #[cfg(feature = "session-evidence")]
    evidence_attempt: Option<AttemptObservation>,
    pub tool_defs: Vec<ToolDef>,
    pub budget: BudgetGuard,
    pub last_compaction_step: Option<u32>,
    pub cancel: CancelToken,
    /// Set once the run emitted its terminal event (completed, failed or
    /// aborted), so a racing cancellation cannot add a second one.
    pub finished: bool,
    pub run_hook_ctx: crate::hook::RunHookContext,
    pub request_bus: RequestBus,
    pub child_registry: ChildRunRegistry,
    /// Subscriber list; index 0 is the primary (blocking send), rest use try_send.
    pub event_subs: Vec<EventSink>,
    pub webhook_runtime: Option<WebhookRuntime>,
    pub repeated_failures: HashMap<(String, ErrorKind), Vec<ToolError>>,
    /// Set when this worker emits `RunFailed`; supervisor reads via stop reason.
    pub last_failure: Option<RunFailureKind>,
}

/// The store and id a run's session log is written to.
#[derive(Clone)]
pub(crate) struct SessionBinding {
    pub gate: Arc<super::input::Gate>,
    pub store: Arc<dyn SessionStore>,
    pub session_id: String,
    pub policy: CheckpointPolicy,
}

impl SessionBinding {
    pub(crate) fn from_config(config: &AgentConfig) -> Option<Self> {
        match (&config.session_store, &config.session_id) {
            (Some(store), Some(session_id)) => Some(Self {
                store: Arc::clone(store),
                session_id: session_id.clone(),
                policy: config.checkpoint_policy,
                gate: config.input_gate.clone(),
            }),
            _ => None,
        }
    }
}

struct PreparedHandoffTransition {
    messages: Vec<Message>,
    config: AgentConfig,
    registry: ToolRegistry,
    tool_defs: Vec<ToolDef>,
    budget: BudgetGuard,
}

impl AgentRunState {
    /// Refresh the terminal fields of `run_hook_ctx` before calling
    /// `on_run_end` or `on_run_error`. Must be called at all 7 exit points.
    fn refresh_terminal_hook_ctx(&mut self, step: u32) {
        self.run_hook_ctx.step = step;
        self.run_hook_ctx.budget_used = self.budget.usage().clone();
        self.run_hook_ctx.final_messages = self.log.messages().to_vec();
        self.run_hook_ctx.active_config = Some(self.config.clone());
    }
}

// ── Constructor args ──────────────────────────────────────────────────────────

/// Resume payload: the session log a resumed run continues, plus any new
/// user turn to record before the first step.
#[derive(Clone)]
pub(crate) struct ResumeState {
    pub explicit: bool,
    pub log: SessionLog,
    pub input: Option<Vec<ContentBlock>>,
}

#[derive(Clone)]
pub(crate) struct AgentRunArgs {
    pub run_id: RunId,
    pub config: AgentConfig,
    pub input: Vec<ContentBlock>,
    pub model: Arc<dyn ModelAdapter>,
    pub registry: ToolRegistry,
    pub event_tx: mpsc::Sender<RuntimeEvent>,
    pub request_bus: RequestBus,
    pub child_registry: ChildRunRegistry,
    /// `None` on a fresh start; `Some` when resuming a session log.
    pub resume: Option<ResumeState>,
    /// Extra messages to prepend (between system prompt and user input) on a fresh start.
    pub initial_messages: Vec<crate::model::Message>,
    /// Pre-wired secondary subscribers (e.g. start-with-watchers channels).
    /// Included in `event_subs` before the first emit so observation begins at
    /// `RunStarted`. Empty for ordinary `AgentRun::start` / post-start attach.
    pub initial_event_subs: Vec<mpsc::Sender<RuntimeEvent>>,
    /// When set, each `initial_event_subs` entry is a watcher secondary that
    /// participates in multi-watcher action arbitration (SB-7).
    pub watcher_wave_bus: Option<std::sync::Arc<dyn FanoutWaveBus>>,
    /// Shared by every worker of the run (across restarts) and its handle.
    pub cancel: CancelToken,
}

// ── WorkerActor ───────────────────────────────────────────────────────────────

pub(crate) struct WorkerActor {
    pub(super) endpoint: Arc<std::sync::Mutex<Option<ActorRef<AgentMsg>>>>,
}

impl Actor for WorkerActor {
    type Msg = AgentMsg;
    type State = AgentRunState;
    type Arguments = AgentRunArgs;

    #[allow(clippy::too_many_lines)] // justified: Preserve startup ordering across hooks, session binding and tools.
    async fn pre_start(
        &self,
        myself: ActorRef<AgentMsg>,
        args: AgentRunArgs,
    ) -> Result<AgentRunState, ActorProcessingErr> {
        let AgentRunArgs {
            run_id,
            mut config,
            input,
            model,
            mut registry,
            event_tx,
            request_bus,
            child_registry,
            resume,
            initial_messages,
            initial_event_subs,
            watcher_wave_bus,
            cancel,
        } = args;
        backfill_context_window_size(&mut config, model.as_ref());
        let event_subs = build_pre_start_event_subs(event_tx, initial_event_subs, watcher_wave_bus);

        emit(&event_subs, RuntimeEvent::RunStarted { run_id }).await;

        let agent_name = config.name.clone();
        let mut run_hook_ctx = crate::hook::RunHookContext {
            run_id,
            agent_name,
            step: 0,
            budget_used: crate::budget::BudgetUsage::default(),
            final_messages: vec![],
            active_config: None,
        };
        crate::hook::runner::run_on_run_start(
            &config.hooks,
            &mut run_hook_ctx,
            primary(&event_subs),
        )
        .await;

        let waiting = resume
            .as_ref()
            .filter(|r| r.log.projection().approvals.current().is_some());
        let parked = waiting.is_some_and(|r| !r.explicit);
        // A parked group can still settle a denial or an unknown outcome
        // without access to arguments. Only dispatch requires those bytes.
        let unsupported = match &config.durable_approval {
            Some(o) if waiting.is_none() => {
                !crate::capabilities::Capabilities::approval_ready(&config)
                    || !tokio::fs::metadata(&o.directory)
                        .await
                        .is_ok_and(|m| m.is_dir())
            }
            _ => false,
        };
        let invalid_context =
            !super::context::check_history(&config, resume.as_ref().map(|r| &r.log));
        if parked || unsupported || invalid_context {
            let reason = if invalid_context {
                "context authorization missing or changed"
            } else if parked {
                "approval_required"
            } else {
                "durable_approval_unsupported"
            };
            return Ok(fail_pre_start(
                &myself,
                &event_subs,
                run_id,
                config,
                model,
                registry,
                request_bus,
                child_registry.clone(),
                run_hook_ctx,
                reason.into(),
            )
            .await);
        }
        let webhook_runtime = if config.runtime.webhook_enabled {
            match start_webhook_server().await {
                Ok(rt) => Some(rt),
                Err(error) => {
                    emit(&event_subs, RuntimeEvent::RuntimeWarning { message: error }).await;
                    None
                }
            }
        } else {
            None
        };

        if let Err(error) = connect_mcp_servers(&config, &mut registry).await {
            return Ok(fail_pre_start(
                &myself,
                &event_subs,
                run_id,
                config,
                model,
                registry,
                request_bus,
                child_registry.clone(),
                run_hook_ctx,
                error.message,
            )
            .await);
        }

        if config.runtime.code_execution_enabled {
            if let Err(error) =
                register_code_execution_tools(&config, &mut registry, &event_subs).await
            {
                return Ok(fail_pre_start(
                    &myself,
                    &event_subs,
                    run_id,
                    config,
                    model,
                    registry,
                    request_bus,
                    child_registry.clone(),
                    run_hook_ctx,
                    error.to_string(),
                )
                .await);
            }
        }

        let mut disclosed_skills = Vec::new();
        if config.skills.dir.is_some() {
            match register_skills(
                &config.skills,
                config.runtime.skill_tool_policy,
                &mut registry,
                primary(&event_subs),
            )
            .await
            {
                Ok(registration) => disclosed_skills = registration.disclosed,
                Err(error) => {
                    return Ok(fail_pre_start(
                        &myself,
                        &event_subs,
                        run_id,
                        config,
                        model,
                        registry,
                        request_bus,
                        child_registry.clone(),
                        run_hook_ctx,
                        format!("skill loading failed: {error}"),
                    )
                    .await);
                }
            }
        }

        register_handoff_tools(&mut config, &mut registry, &event_subs).await;

        let unfiltered_registry = registry.clone();
        let mut registry = registry.filter_by_allowed(&config.runtime.allowed_tools);
        // Do not direct the model to a loader excluded by the host.
        if !registry.contains("load_skill") {
            disclosed_skills.clear();
        }
        if let Err(error) = registry.validate_metadata_links() {
            return Ok(fail_pre_start(
                &myself,
                &event_subs,
                run_id,
                config,
                model,
                registry,
                request_bus,
                child_registry.clone(),
                run_hook_ctx,
                format!("tool metadata validation failed: {error}"),
            )
            .await);
        }

        let session = SessionBinding::from_config(&config);
        let resuming = resume.is_some();
        let new_work = resume.as_ref().is_none_or(|r| r.input.is_some());
        let run_started = SessionEventKind::RunStarted {
            run_id,
            agent_name: config.name.clone(),
        };
        let take_next = resume
            .as_ref()
            .is_some_and(|r| r.explicit && r.input.is_none());
        let mut log = build_startup_log(
            resume,
            run_started,
            startup_system_prompt(&config, &disclosed_skills),
            initial_messages,
            input,
        );
        if session.is_none() && config.context.is_some() {
            log.append(SessionEventKind::ExecutionDescribed {
                fingerprint: crate::session::inspection::ExecutionDescription::effective(
                    &config,
                    model.as_ref(),
                    &registry,
                ),
            });
        }
        if let Some(binding) = &session {
            if take_next && binding.store.reliable_inputs() {
                super::input::follow_up(&mut log, true);
            }
            if new_work && binding.store.reliable_inputs() {
                log.append(SessionEventKind::InputV1 {
                    fact: crate::session::input::Fact::Start,
                });
            }
            log.append(SessionEventKind::ExecutionDescribed {
                fingerprint: crate::session::inspection::ExecutionDescription::effective(
                    &config,
                    model.as_ref(),
                    &registry,
                ),
            });
            let opened = async {
                if config.session_writer.get().is_none() {
                    if let Some(writer) = binding.store.acquire_writer(&binding.session_id).await? {
                        let _ = config.session_writer.set(writer);
                    }
                }
                open_session_log(binding, resuming, &config.name, &mut log).await
            }
            .await;
            if let Err(error) = opened {
                return Ok(fail_pre_start(
                    &myself,
                    &event_subs,
                    run_id,
                    config,
                    model,
                    registry,
                    request_bus,
                    child_registry.clone(),
                    run_hook_ctx,
                    format!("session log: {error}"),
                )
                .await);
            }
        }

        #[cfg(feature = "session-evidence")]
        let evidence = config
            .session_evidence
            .as_ref()
            .zip(session.as_ref())
            .and_then(|(capture, binding)| {
                capture.bind_run(&binding.store, &binding.session_id, log.events().first())
            });

        let tool_defs = match prepare_initial_tool_defs(&config, &mut registry) {
            Ok(defs) => defs,
            Err(error) => {
                emit(
                    &event_subs,
                    RuntimeEvent::RunFailed {
                        error,
                        kind: RunFailureKind::Other,
                        diagnostic: None,
                    },
                )
                .await;
                myself.cast(AgentMsg::RunStep).ok();
                return Ok(failed_state(
                    run_id,
                    config,
                    model,
                    registry,
                    request_bus,
                    child_registry,
                    event_subs,
                    run_hook_ctx,
                ));
            }
        };

        let budget = if resuming {
            BudgetGuard::with_usage(config.budget.clone(), log.projection().budget_used.clone())
        } else {
            BudgetGuard::new(config.budget.clone())
        };

        myself.cast(AgentMsg::RunStep)?;
        // RunStarted precedes validation. Only a successfully initialized worker
        // may receive live commands, including on supervised restart.
        if let Ok(mut slot) = self.endpoint.lock() {
            *slot = Some(myself.clone());
        }

        Ok(AgentRunState {
            result_validator: None,
            run_id,
            config,
            model,
            unfiltered_registry,
            registry,
            log,
            session,
            #[cfg(feature = "session-evidence")]
            evidence,
            #[cfg(feature = "session-evidence")]
            evidence_attempt: None,
            tool_defs,
            budget,
            last_compaction_step: None,
            cancel,
            finished: false,
            run_hook_ctx,
            request_bus,
            child_registry,
            event_subs,
            webhook_runtime,
            repeated_failures: HashMap::new(),
            last_failure: None,
        })
    }

    async fn handle(
        &self,
        myself: ActorRef<AgentMsg>,
        msg: AgentMsg,
        state: &mut AgentRunState,
    ) -> Result<(), ActorProcessingErr> {
        match msg {
            AgentMsg::RunStep => {
                if state.cancel.is_cancelled() {
                    abort_run(state).await;
                }
                if state.finished {
                    myself.stop(run_failed_stop_reason(state.last_failure));
                    return Ok(());
                }
                let should_continue = run_one_step(state).await;
                if should_continue {
                    myself.cast(AgentMsg::RunStep)?;
                } else {
                    myself.stop(run_failed_stop_reason(state.last_failure));
                }
            }
            AgentMsg::Subscribe(tx) => {
                let subscriber_id = state.event_subs.len() as u64;
                let next_seq = state
                    .event_subs
                    .first()
                    .map(EventSink::sequence_counter)
                    .unwrap_or_else(|| std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)));
                state
                    .event_subs
                    .push(EventSink::secondary(tx, subscriber_id, next_seq));
            }
            AgentMsg::SubscribeWatcher {
                tx,
                wave_bus,
                watcher_index,
            } => {
                let subscriber_id = state.event_subs.len() as u64;
                let next_seq = state
                    .event_subs
                    .first()
                    .map(EventSink::sequence_counter)
                    .unwrap_or_else(|| std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)));
                state.event_subs.push(EventSink::secondary_with_wave(
                    tx,
                    subscriber_id,
                    next_seq,
                    wave_bus,
                    watcher_index,
                ));
            }
            AgentMsg::Input(input, ack) => {
                if !state.finished && !state.cancel.is_cancelled() {
                    let entry = match input {
                        super::LiveInput::Message(text) => SessionEventKind::UserMessage {
                            content: vec![ContentBlock::Text(text)],
                        },
                        super::LiveInput::Steer(text) => SessionEventKind::SystemMessage {
                            content: vec![ContentBlock::Text(text)],
                        },
                    };
                    state.log.append(entry);
                    if let Some(ack) = ack {
                        let _ = ack.send(());
                    }
                }
            }
            AgentMsg::Instruction { key, text } => {
                state
                    .log
                    .append(SessionEventKind::InstructionChanged { key, text });
            }
            AgentMsg::Cancel => {
                abort_run(state).await;
                myself.stop(run_failed_stop_reason(state.last_failure));
            }
        }
        Ok(())
    }

    async fn post_stop(
        &self,
        _myself: ActorRef<AgentMsg>,
        state: &mut AgentRunState,
    ) -> Result<(), ActorProcessingErr> {
        state.request_bus.cancel_run(state.run_id).await;
        Ok(())
    }
}

/// The result of an async job a cancellation stopped waiting for: the job
/// may still complete outside the run.
fn abandoned_async_job_result() -> Value {
    let error = ToolError::fatal(
        "run cancelled while the async job was running; the job may still complete",
    )
    .with_code("ASYNC_JOB_ABANDONED");
    tool_error_result(&error)
}

/// Ends the run as cancelled, unless it already ended: resolves its pending
/// requests, asks the process terminator to stop its external processes,
/// closes the open step, and records and emits `RunAborted`.
async fn abort_run(state: &mut AgentRunState) {
    if state.finished {
        return;
    }
    state.finished = true;
    let cancellation = state
        .cancel
        .cancellation()
        .unwrap_or_else(Cancellation::user);
    state.request_bus.cancel_run(state.run_id).await;
    terminate_processes(state, &cancellation).await;
    state.log.close_aborted_step();
    state.log.append(SessionEventKind::RunAborted {
        reason: cancellation.message.clone(),
        cancel_reason: Some(cancellation.reason),
    });
    persist_terminal(state).await;
    emit(
        &state.event_subs,
        RuntimeEvent::RunAborted {
            reason: cancellation.message,
            cancel_reason: Some(cancellation.reason),
        },
    )
    .await;
}

/// Best effort: a terminator that fails or hangs is reported, not retried.
async fn terminate_processes(state: &AgentRunState, cancellation: &Cancellation) {
    let Some(terminator) = state.config.runtime.process_terminator.clone() else {
        return;
    };
    let outcome = tokio::time::timeout(
        PROCESS_TERMINATION_TIMEOUT,
        terminator.terminate(state.run_id, cancellation),
    )
    .await
    .unwrap_or_else(|_| Err("process termination timed out".into()));
    let (terminated, error) = match outcome {
        Ok(count) => (Some(count), None),
        Err(error) => (None, Some(error)),
    };
    emit(
        &state.event_subs,
        RuntimeEvent::ProcessesTerminated { terminated, error },
    )
    .await;
}

fn prepare_initial_tool_defs(
    config: &AgentConfig,
    registry: &mut ToolRegistry,
) -> Result<Vec<ToolDef>, String> {
    let all_tool_defs = registry.list();
    if !config.runtime.tool_search_enabled {
        return Ok(all_tool_defs);
    }
    let search_tool = Arc::new(SearchToolsTool::new(all_tool_defs));
    let search_def = ToolDef {
        name: search_tool.name().to_string(),
        description: search_tool.description().to_string(),
        input_schema: search_tool.input_schema().clone(),
    };
    registry
        .register(search_tool)
        .map_err(|error| error.to_string())?;
    Ok(vec![search_def])
}

async fn register_handoff_tools(
    config: &mut AgentConfig,
    registry: &mut ToolRegistry,
    event_subs: &[EventSink],
) {
    for handoff in config.handoffs.drain(..) {
        let tool: Arc<dyn Tool> = Arc::new(crate::tool::handoff_tool::HandoffTool::new(handoff));
        if let Err(e) = registry.register(tool) {
            emit(
                event_subs,
                RuntimeEvent::RuntimeWarning {
                    message: format!("failed to register handoff tool: {e}"),
                },
            )
            .await;
        }
    }
}

fn build_pre_start_event_subs(
    event_tx: mpsc::Sender<RuntimeEvent>,
    initial_event_subs: Vec<mpsc::Sender<RuntimeEvent>>,
    watcher_wave_bus: Option<std::sync::Arc<dyn FanoutWaveBus>>,
) -> Vec<EventSink> {
    let next_seq = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1));
    let mut event_subs = Vec::with_capacity(1 + initial_event_subs.len());
    event_subs.push(EventSink::primary(
        event_tx,
        std::sync::Arc::clone(&next_seq),
    ));
    for (idx, tx) in initial_event_subs.into_iter().enumerate() {
        if let Some(ref bus) = watcher_wave_bus {
            event_subs.push(EventSink::secondary_with_wave(
                tx,
                (idx + 1) as u64,
                std::sync::Arc::clone(&next_seq),
                std::sync::Arc::clone(bus),
                idx,
            ));
        } else {
            event_subs.push(EventSink::secondary(
                tx,
                (idx + 1) as u64,
                std::sync::Arc::clone(&next_seq),
            ));
        }
    }
    event_subs
}

/// Level-1 skill disclosure: scanned skill metadata rides at the tail of the
/// system prompt (or forms the whole System message when no prompt was
/// configured). `Off` injects nothing.
fn startup_system_prompt(config: &AgentConfig, disclosed_skills: &[SkillSummary]) -> String {
    if config.skills.disclosure == SkillDisclosure::Off {
        config.system_prompt.clone()
    } else {
        with_disclosure_block(&config.system_prompt, disclosed_skills)
    }
}

/// Build the session log for a fresh start, or continue a resumed one.
fn build_startup_log(
    resume: Option<ResumeState>,
    run_started: SessionEventKind,
    system_prompt: String,
    initial_messages: Vec<Message>,
    input: Vec<ContentBlock>,
) -> SessionLog {
    if let Some(rs) = resume {
        let mut log = rs.log;
        if log.projection().approvals.current().is_some() {
            return log;
        }
        log.close_interrupted_step();
        if rs.input.is_some() && log.projection().inputs.work().is_some() {
            log.append(SessionEventKind::RunAborted {
                reason: Some("superseded by explicit input".into()),
                cancel_reason: None,
            });
        }
        log.append(run_started);
        if let Some(content) = rs.input {
            log.append(SessionEventKind::UserMessage { content });
        }
        return log;
    }
    let mut log = SessionLog::new();
    log.append(run_started);
    log.append(SessionEventKind::SystemMessage {
        content: vec![ContentBlock::Text(system_prompt)],
    });
    for message in initial_messages {
        log.append_message(message);
    }
    log.append(SessionEventKind::UserMessage { content: input });
    log
}

/// Opens the session a run writes to and makes the startup events durable.
///
/// A resumed run first flushes what the store already accepted, so a crash
/// right after resuming cannot lose it, and records the policy it now writes
/// under in the session metadata.
async fn open_session_log(
    binding: &SessionBinding,
    resuming: bool,
    agent_name: &str,
    log: &mut SessionLog,
) -> Result<(), SessionError> {
    if resuming {
        binding.store.flush(&binding.session_id).await?;
        if let Some(meta) = binding.store.get_meta(&binding.session_id).await? {
            if meta.checkpoint_policy != binding.policy {
                let meta = meta.with_checkpoint_policy(binding.policy);
                binding.store.put_meta(&meta).await?;
            }
        }
    } else {
        open_fresh_session(binding, agent_name).await?;
    }
    persist_durable(binding, log).await
}

/// A fresh run owns its session from the first event: it refuses a session
/// that already holds events and records the session's metadata.
async fn open_fresh_session(
    binding: &SessionBinding,
    agent_name: &str,
) -> Result<(), SessionError> {
    ensure_fresh_session(binding).await?;
    let meta =
        SessionMeta::new(&binding.session_id, agent_name).with_checkpoint_policy(binding.policy);
    binding.store.put_meta(&meta).await
}

pub(crate) async fn ensure_fresh_session(binding: &SessionBinding) -> Result<(), SessionError> {
    if binding.store.read(&binding.session_id, 1).await?.is_empty() {
        Ok(())
    } else {
        Err(SessionError::AlreadyExists(binding.session_id.clone()))
    }
}

/// Hands the log's unpersisted events to the store, then crosses the
/// store's durability barrier.
async fn persist_durable(
    binding: &SessionBinding,
    log: &mut SessionLog,
) -> Result<(), SessionError> {
    let mut dirty = binding.gate.dirty.lock().await;
    binding.sync_inputs(log, &mut dirty).await?;
    write_locked(binding, log).await
}
pub(super) async fn write_locked(
    binding: &SessionBinding,
    log: &mut SessionLog,
) -> Result<(), SessionError> {
    if log.projection().approvals.invalid {
        return Err(SessionError::Storage("invalid approval transition".into()));
    }
    if log.projection().inputs.invalid {
        return Err(SessionError::Storage(
            "invalid reliable input transition".into(),
        ));
    }
    let pending = log.unpersisted();
    if !pending.is_empty() {
        binding.store.append(&binding.session_id, pending).await?;
        log.mark_persisted();
    }
    binding.store.flush(&binding.session_id).await
}

/// Reports the ledger events recorded since the last report (dispatch
/// markers and settled results) on the event stream. Runs at every
/// checkpoint and before every terminal event.
async fn report_ledger(state: &mut AgentRunState, subs: &[EventSink]) {
    let events: Vec<RuntimeEvent> = state
        .log
        .take_unobserved()
        .iter()
        .filter_map(|event| {
            let observed = ledger_event(&event.kind);
            #[cfg(feature = "session-evidence")]
            if observed.is_some() {
                if let Some(attempt) = &state.evidence_attempt {
                    attempt.event(event);
                }
            }
            observed
        })
        .collect();
    for event in events {
        emit(subs, event).await;
    }
}

fn ledger_event(kind: &SessionEventKind) -> Option<RuntimeEvent> {
    match kind {
        SessionEventKind::ToolDispatched {
            tool_use_id,
            tool_name,
            ..
        } => Some(RuntimeEvent::ToolDispatched {
            tool_use_id: tool_use_id.clone(),
            tool_name: tool_name.clone(),
        }),
        SessionEventKind::ToolResult {
            tool_use_id,
            content,
        } => {
            // Error results have the shape `tool_error_result` produces.
            let error = content
                .as_object()
                .filter(|o| o.len() == 1)
                .and_then(|o| o.get("error"))
                .filter(|e| e.get("message").is_some());
            Some(RuntimeEvent::ToolSettled {
                tool_use_id: tool_use_id.clone(),
                is_error: error.is_some(),
                error_code: error
                    .and_then(|e| e.get("code"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        }
        _ => None,
    }
}

/// A point in a run where the session log may be made durable.
#[derive(Debug, Clone, Copy)]
enum Checkpoint {
    /// After `StepStarted`, before the model request.
    StepStart,
    /// After a `ToolDispatched` marker, before the tool runs.
    BeforeDispatch { side_effect: bool },
    /// After a tool result was recorded.
    AfterToolResult,
    /// After `StepEnded`.
    StepEnd,
}

impl Checkpoint {
    fn due(self, policy: CheckpointPolicy) -> bool {
        match self {
            Checkpoint::StepStart | Checkpoint::StepEnd => true,
            Checkpoint::BeforeDispatch { side_effect: true } => true,
            Checkpoint::BeforeDispatch { side_effect: false } | Checkpoint::AfterToolResult => {
                policy == CheckpointPolicy::EveryTool
            }
        }
    }
}

/// Makes the log durable when the session's policy asks for it at `point`.
/// A store that refuses the log fails the run: continuing would leave the
/// host's execution state behind the run.
async fn checkpoint(state: &mut AgentRunState, subs: &[EventSink], point: Checkpoint) -> bool {
    report_ledger(state, subs).await;
    let Some(binding) = state.session.clone() else {
        return true;
    };
    let approval_result = matches!(point, Checkpoint::AfterToolResult)
        && state.log.projection().approvals.current().is_some();
    if !approval_result && !point.due(binding.policy) {
        return true;
    }
    let result = if matches!(point, Checkpoint::StepStart) && binding.store.reliable_inputs() {
        let mut dirty = binding.gate.dirty.lock().await;
        async {
            binding.sync_inputs(&mut state.log, &mut dirty).await?;
            let step = state.log.step();
            for id in super::input::corrections(&state.log) {
                state.log.append(SessionEventKind::InputV1 {
                    fact: crate::session::input::Fact::Included { id, step },
                });
            }
            write_locked(&binding, &mut state.log).await
        }
        .await
    } else {
        persist_durable(&binding, &mut state.log).await
    };
    match result {
        Ok(()) => {
            #[cfg(feature = "session-evidence")]
            record_durable_through(state);
            true
        }
        Err(error) => {
            emit_run_failed(
                state,
                subs,
                format!("session checkpoint failed: {error}"),
                RunFailureKind::Other,
            )
            .await;
            false
        }
    }
}

/// Makes the log durable after a terminal event. The run is ending either
/// way, so a store failure is reported as a warning.
async fn persist_terminal(state: &mut AgentRunState) {
    let subs = state.event_subs.clone();
    report_ledger(state, &subs).await;
    let Some(binding) = state.session.clone() else {
        return;
    };
    let result = persist_durable(&binding, &mut state.log).await;
    #[cfg(feature = "session-evidence")]
    if result.is_ok() {
        record_durable_through(state);
    }
    if let Err(error) = result {
        emit(
            &state.event_subs,
            RuntimeEvent::RuntimeWarning {
                message: format!("session log persistence failed: {error}"),
            },
        )
        .await;
    }
}

#[cfg(feature = "session-evidence")]
fn record_durable_through(state: &AgentRunState) {
    if let Some(evidence) = &state.evidence {
        evidence.record(
            state.run_id,
            state.log.step(),
            EvidenceKind::SessionDurableThrough {
                seq: state.log.next_seq().saturating_sub(1),
            },
        );
    }
}

#[cfg(feature = "session-evidence")]
fn record_local_decision(state: &AgentRunState, decision: LocalDecision) {
    if let Some(evidence) = &state.evidence {
        evidence.record(
            state.run_id,
            state.log.step(),
            EvidenceKind::LocalDecision { decision },
        );
    }
}

async fn register_code_execution_tools(
    config: &AgentConfig,
    registry: &mut ToolRegistry,
    event_subs: &[EventSink],
) -> Result<(), ToolError> {
    let tools = CodeExecutionMcpServer::tools(config.runtime.code_execution_executor.clone())?;
    for tool in tools {
        if let Err(error) = registry.register(tool) {
            emit(
                event_subs,
                RuntimeEvent::RuntimeWarning {
                    message: format!("failed to register code execution tool: {error}"),
                },
            )
            .await;
        }
    }
    Ok(())
}

// ── Per-step logic ────────────────────────────────────────────────────────────

/// Runs `after_tool` hooks for the just-pushed tool result and applies any
/// rewrite the hooks made to `ctx.tool_output`. Returns `Err(reason)` if a hook
/// aborted the run. The current output is read from (and written back to) the
/// last entry of `tool_results`.
#[allow(clippy::too_many_arguments)] // justified: per-call context for the after_tool hook chain
async fn finalize_after_tool(
    hooks: &[std::sync::Arc<dyn crate::hook::Hook>],
    subs: &[EventSink],
    run_id: RunId,
    tool_name: &str,
    tool_input: &serde_json::Value,
    tool_meta: &crate::tool::ToolMetadata,
    tool_results: &mut [ContentBlock],
) -> Result<(), String> {
    let current_output = tool_results.last().and_then(|b| match b {
        ContentBlock::ToolResult { content, .. } => Some(content.clone()),
        _ => None,
    });
    let mut ctx = crate::hook::ToolHookContext {
        run_id,
        tool_name: tool_name.to_string(),
        tool_input: tool_input.clone(),
        tool_metadata: tool_meta.clone(),
        tool_output: current_output.clone(),
    };
    if let crate::hook::HookAction::Abort(reason) =
        crate::hook::runner::run_after_tool(hooks, &mut ctx, primary(subs)).await
    {
        return Err(reason);
    }
    if let Some(modified) = ctx.tool_output {
        if Some(&modified) != current_output.as_ref() {
            if let Some(ContentBlock::ToolResult { content, .. }) = tool_results.last_mut() {
                *content = modified;
            }
        }
    }
    Ok(())
}

fn should_retry_tool_error(error: &ToolError, attempt: u32) -> bool {
    if attempt >= TOOL_RETRY_MAX_ATTEMPTS {
        return false;
    }

    match error.retry {
        RetryHint::Safe => error.kind == ErrorKind::Transient,
        RetryHint::Caution => true,
        RetryHint::Unsafe => false,
    }
}

fn budget_violation_kind(violation: &crate::budget::BudgetViolation) -> &'static str {
    match violation {
        crate::budget::BudgetViolation::MaxTokensExceeded => "tokens",
        crate::budget::BudgetViolation::MaxToolCallsExceeded => "tool_calls",
        crate::budget::BudgetViolation::MaxDurationExceeded => "duration",
        crate::budget::BudgetViolation::MaxCostExceeded => "cost",
    }
}

fn tool_retry_delay(next_attempt: u32) -> Duration {
    let exponent = next_attempt.saturating_sub(2).min(8);
    TOOL_RETRY_BASE_DELAY.saturating_mul(1 << exponent)
}

/// What an approval request asks.
struct ApprovalAsk {
    kind: &'static str,
    context: ApprovalContext,
    /// The permission decision behind the ask, for the request payload.
    permission: Option<Value>,
}

/// Raises a tool-approval request on the run tree's request bus, records its
/// lifecycle in the session log, and waits for the host, the run's request
/// timeout, or the run to stop. Anything but an approving response fails
/// closed.
async fn await_tool_approval(
    state: &mut AgentRunState,
    subs: &[EventSink],
    tool_call: &ToolCall,
    ask: ApprovalAsk,
) -> RequestResolution {
    let ApprovalAsk {
        kind,
        context,
        permission,
    } = ask;
    let run_id = state.run_id;
    let id = RequestId::new(run_id, state.log.projection().requests_opened + 1);
    let kind = RequestKind::new(kind);
    let mut payload = json!({ "tool_call": tool_call, "context": context });
    if let Some(permission) = permission {
        payload["permission"] = permission;
    }
    let request = PendingRequest {
        id: id.clone(),
        run_id,
        kind: kind.clone(),
        payload: payload.clone(),
        target: RequestTarget::ToolCall {
            tool_use_id: tool_call.id.clone(),
            tool_name: tool_call.name.clone(),
        },
    };
    state.log.append(SessionEventKind::RequestOpened {
        request: request.clone(),
    });
    let rx = state.request_bus.open(request.clone()).await;
    let started = Instant::now();
    emit(subs, RuntimeEvent::RequestOpened { request }).await;
    emit(
        subs,
        RuntimeEvent::ApprovalRequested {
            request_id: id.clone(),
            kind: kind.clone(),
            payload,
            tool_call: tool_call.clone(),
            context: context.clone(),
        },
    )
    .await;

    let bus = state.request_bus.clone();
    let cancel = state.cancel.clone();
    let wait = tokio::time::timeout(state.config.runtime.request_timeout, rx);
    let resolution = tokio::select! {
        biased;
        () = cancel.cancelled() => {
            bus.close(&id).await;
            RequestResolution::Cancelled
        }
        waited = wait => match waited {
            Ok(Ok(resolution)) => resolution,
            Ok(Err(_)) => RequestResolution::Cancelled,
            Err(_) => {
                bus.close(&id).await;
                RequestResolution::TimedOut
            }
        },
    };
    state.log.append(SessionEventKind::RequestResolved {
        request_id: id.clone(),
        resolution: resolution.clone(),
    });
    telemetry::record_approval(resolution_label(&resolution), started.elapsed());
    emit(
        subs,
        RuntimeEvent::RequestResolved {
            request_id: id.clone(),
            kind,
            resolution: resolution.clone(),
        },
    )
    .await;
    let event = if resolution.is_approved() {
        RuntimeEvent::ApprovalGranted {
            request_id: id,
            tool_call: tool_call.clone(),
            context,
        }
    } else {
        RuntimeEvent::ApprovalDenied {
            request_id: id,
            tool_call: tool_call.clone(),
            context,
        }
    };
    emit(subs, event).await;
    resolution
}

fn resolution_label(resolution: &RequestResolution) -> &'static str {
    match resolution {
        RequestResolution::Responded { response } if response.is_approved() => "granted",
        RequestResolution::Responded { .. } => "denied",
        RequestResolution::Withdrawn => "withdrawn",
        RequestResolution::TimedOut => "timeout",
        _ => "cancelled",
    }
}

/// The tool result for a call whose approval was not granted.
fn approval_refused_error(resolution: &RequestResolution) -> ToolError {
    match resolution {
        RequestResolution::Withdrawn => {
            ToolError::fatal("approval request withdrawn").with_code("APPROVAL_WITHDRAWN")
        }
        RequestResolution::TimedOut => {
            ToolError::fatal("approval request timed out").with_code("APPROVAL_TIMEOUT")
        }
        RequestResolution::Responded {
            response:
                RequestResponse {
                    decision:
                        RequestDecision::Deny {
                            reason: Some(reason),
                        },
                    ..
                },
        } => ToolError::fatal(format!("tool call denied by user: {reason}"))
            .with_code("APPROVAL_DENIED"),
        RequestResolution::Responded { .. } => {
            ToolError::fatal("tool call denied by user").with_code("APPROVAL_DENIED")
        }
        _ => ToolError::fatal("approval request cancelled").with_code("APPROVAL_CANCELLED"),
    }
}

async fn record_repeated_failure(
    state: &mut AgentRunState,
    subs: &[EventSink],
    tool_name: &str,
    error: &ToolError,
) -> Result<(), String> {
    let key = (tool_name.to_string(), error.kind);
    let history = state.repeated_failures.entry(key).or_default();
    history.push(error.clone());

    let threshold = state.config.runtime.repeated_failure.threshold;
    if history.len() < threshold {
        return Ok(());
    }

    let ctx = crate::hook::RepeatedFailureHookContext {
        run_id: state.run_id,
        tool_name: tool_name.to_string(),
        error_kind: error.kind,
        error_history: history.clone(),
        count: history.len(),
    };

    match crate::hook::runner::run_on_repeated_failure(&state.config.hooks, &ctx, primary(subs))
        .await
    {
        crate::hook::HookAction::Abort(reason) => Err(reason),
        crate::hook::HookAction::Continue
        | crate::hook::HookAction::Skip
        | crate::hook::HookAction::Reject(_) => Ok(()),
    }
}

async fn check_step_limits(state: &mut AgentRunState, subs: &[EventSink]) -> bool {
    let step = state.log.step();

    if step >= state.config.runtime.max_steps {
        state.refresh_terminal_hook_ctx(step);
        crate::hook::runner::run_on_run_error(
            &state.config.hooks,
            &state.run_hook_ctx,
            "max_steps_reached",
            primary(subs),
        )
        .await;
        emit_run_failed(
            state,
            subs,
            "max_steps_reached",
            RunFailureKind::MaxStepsReached,
        )
        .await;
        return false;
    }

    check_budget(state, subs, step).await
}

async fn check_budget(state: &mut AgentRunState, subs: &[EventSink], step: u32) -> bool {
    if let Some(violation) = state.budget.check() {
        telemetry::record_budget_exceeded(budget_violation_kind(&violation));
        emit(
            subs,
            RuntimeEvent::BudgetWarning {
                used: state.budget.usage().clone(),
                limit: state.budget.config().clone(),
            },
        )
        .await;
        let error = format!("budget_exceeded: {violation}");
        state.refresh_terminal_hook_ctx(step);
        crate::hook::runner::run_on_run_error(
            &state.config.hooks,
            &state.run_hook_ctx,
            &error,
            primary(subs),
        )
        .await;
        emit_run_failed(state, subs, error, RunFailureKind::BudgetExceeded).await;
        return false;
    }

    true
}

async fn call_model_phase(
    state: &mut AgentRunState,
    subs: &[EventSink],
    limits: &mut Preflight,
) -> Option<(ModelResponse, ResponseGuard)> {
    let step = state.log.step();
    let run_id = state.run_id;

    emit(subs, RuntimeEvent::ModelCallStarted { step }).await;

    // Snapshot the message history before this step's hooks.
    // Each before_model invocation (including retries) receives a fresh clone
    // of this snapshot, so hook injections are ephemeral: they are passed to
    // the model for this call but never accumulate in the durable conversation
    // history projected from the session log.
    let mut pre_step_messages = state.log.projection().model_messages();
    let mut retry_attempt: u32 = 0;
    loop {
        // A correction received during a failed attempt belongs in the
        // next request. Keep the per-step summary allowance across retries.
        if retry_attempt > 0
            && state
                .session
                .as_ref()
                .is_some_and(|b| b.store.reliable_inputs())
        {
            if !checkpoint(state, subs, Checkpoint::StepStart).await {
                return None;
            }
            pre_step_messages = state.log.projection().model_messages();
        }
        let planned = match super::context::prepare(state).await {
            Ok(plan) => plan,
            Err(reason) => {
                if state.cancel.is_cancelled() {
                    abort_run(state).await;
                } else {
                    emit_run_failed(state, subs, reason, RunFailureKind::Other).await;
                }
                return None;
            }
        };
        // Build per-attempt call context from the clean pre-step snapshot.
        // Hook mutations stay inside call_messages; the session log is untouched.
        let mut request = {
            let mut model_ctx = crate::hook::ModelHookContext {
                run_id,
                messages: planned
                    .as_ref()
                    .map_or_else(|| pre_step_messages.clone(), |p| p.messages.clone()),
                model_spec: state.config.model.spec.clone(),
                response: None,
            };
            match crate::hook::runner::run_before_model(
                &state.config.hooks,
                &mut model_ctx,
                primary(subs),
            )
            .await
            {
                crate::hook::ModelHookAction::Abort(reason) => {
                    #[cfg(feature = "session-evidence")]
                    record_local_decision(state, LocalDecision::HookBlocked);
                    state.refresh_terminal_hook_ctx(step);
                    crate::hook::runner::run_on_run_error(
                        &state.config.hooks,
                        &state.run_hook_ctx,
                        &reason,
                        primary(subs),
                    )
                    .await;
                    emit_run_failed(state, subs, reason, RunFailureKind::Other).await;
                    return None;
                }
                crate::hook::ModelHookAction::Continue => {}
            }
            model_ctx
        };

        if planned
            .as_ref()
            .is_some_and(|plan| !plan.accepts(&request.messages))
            || state.config.context.as_ref().is_some_and(|c| !c.granted())
        {
            #[cfg(feature = "session-evidence")]
            record_local_decision(state, LocalDecision::HookBlocked);
            emit_run_failed(
                state,
                subs,
                "context changed or revoked after hook",
                RunFailureKind::Other,
            )
            .await;
            return None;
        }
        limits.summary_blocked = planned.as_ref().is_some_and(|p| !p.can_summarize);
        let result = preflight(state, subs, limits, &mut pre_step_messages, &mut request).await;
        if let Err(reason) = result {
            if reason == Rejection::Cancelled || state.cancel.is_cancelled() {
                abort_run(state).await;
            } else {
                #[cfg(feature = "session-evidence")]
                record_local_decision(state, LocalDecision::ContextRejected);
                let estimate = ContextBudget::estimate(
                    &state.config.model,
                    &request.messages,
                    &state.tool_defs,
                );
                fail_context(
                    state,
                    subs,
                    format!("context window exceeded: {reason:?}, estimated {estimate:?}"),
                    None,
                )
                .await;
            }
            return None;
        }
        let call_messages = request.messages;

        let message_id = format!("msg_{}", uuid::Uuid::new_v4());
        emit(
            subs,
            RuntimeEvent::MessageStarted {
                message_id: message_id.clone(),
                step,
            },
        )
        .await;
        #[cfg(feature = "session-evidence")]
        let mut evidence_attempt = None;
        let guard = ResponseGuard {
            cancel: state.cancel.clone(),
            validity: planned.map(|p| p.validity).unwrap_or_default(),
        };
        if guard.validity.invalid() {
            guard.end_message(subs, message_id, None).await;
            emit_run_failed(
                state,
                subs,
                "context revoked or expired before dispatch",
                RunFailureKind::Other,
            )
            .await;
            return None;
        }
        let raw_response = dispatch_model_call(
            state,
            &call_messages,
            (&message_id, guard.clone()),
            retry_attempt,
            #[cfg(feature = "session-evidence")]
            &mut evidence_attempt,
        )
        .await;
        #[cfg(feature = "session-evidence")]
        {
            if let Some(attempt) = &evidence_attempt {
                attempt.finish(match &raw_response {
                    Some(Ok(_)) => AttemptOutcome::Returned,
                    Some(Err(_)) => AttemptOutcome::AdapterError,
                    None => AttemptOutcome::Cancelled,
                });
            } else if raw_response.is_none() {
                record_local_decision(state, LocalDecision::CancelledBeforeAdapter);
            }
            state.evidence_attempt = evidence_attempt;
        }

        guard
            .end_message(
                subs,
                message_id,
                raw_response.as_ref().and_then(|r| r.as_ref().ok()),
            )
            .await;
        let Some(raw_response) = raw_response else {
            abort_run(state).await;
            return None;
        };

        match raw_response {
            Ok(response) => {
                // Already billed. Skip hooks after revocation and let the caller
                // account for the attempt before rejecting it.
                if !guard.allows_output() {
                    return Some((response, guard));
                }
                return apply_after_model_hooks(state, subs, call_messages, response)
                    .await
                    .map(|response| (response, guard));
            }
            Err(_) if guard.cancel.is_cancelled() => {
                abort_run(state).await;
                return None;
            }
            Err(error) => {
                if is_context_error(&error) {
                    fail_context(
                        state,
                        subs,
                        "context window exceeded: adapter rejected input".into(),
                        error.diagnostic().map(crate::events::RunDiagnostic::Model),
                    )
                    .await;
                    return None;
                }
                if !handle_model_error_or_retry(state, subs, &error, retry_attempt).await {
                    return None;
                }
                retry_attempt += 1;
            }
        }
    }
}

/// Backfills `ModelSpec.context_window_size` from the model's catalog-reported
/// capabilities (v0.13 Issue 003, SDK-C3).
///
/// Adapters built through the provider registry carry the catalog's
/// `context_window` in `capabilities().context_window_size`, but the runtime
/// `ModelSpec` used to default it to `None` — which silently disabled both the
/// pre-call context-window validation ([`preflight`]) and the
/// compaction threshold. Applied once at run start, the resolution rule is:
///
/// - an explicit `context_window_size` in the config always wins — a
///   caller-set value is never overwritten;
/// - otherwise the catalog value reported by the model is copied in;
/// - when the model reports no context window, the field stays `None` and
///   validation/compaction keep their previous disabled behavior.
pub(crate) fn backfill_context_window_size(config: &mut AgentConfig, model: &dyn ModelAdapter) {
    if config.model.spec.context_window_size.is_none() {
        config.model.spec.context_window_size = model.capabilities().context_window_size;
    }
}

#[derive(Default)]
struct Preflight {
    summary_blocked: bool,
    reduction_used: bool,
    summary_used: bool,
}

fn is_context_error(error: &crate::model::ModelError) -> bool {
    [
        error.code.as_deref(),
        error.upstream.as_ref().and_then(|e| e.code.as_deref()),
    ]
    .into_iter()
    .flatten()
    .any(|code| {
        [
            "context_window_exceeded",
            "context_length_exceeded",
            "model_context_window_exceeded",
            "ContextWindowExceeded",
        ]
        .iter()
        .any(|known| code.eq_ignore_ascii_case(known))
    })
}

async fn fail_context(
    state: &mut AgentRunState,
    subs: &[EventSink],
    error: String,
    diagnostic: Option<crate::events::RunDiagnostic>,
) {
    state.refresh_terminal_hook_ctx(state.log.step());
    crate::hook::runner::run_on_run_error(
        &state.config.hooks,
        &state.run_hook_ctx,
        &error,
        primary(subs),
    )
    .await;
    emit_failure(
        state,
        subs,
        error,
        RunFailureKind::ContextWindowExceeded,
        diagnostic,
    )
    .await;
}

async fn preflight(
    state: &mut AgentRunState,
    subs: &[EventSink],
    limits: &mut Preflight,
    base: &mut Vec<Message>,
    ctx: &mut crate::hook::ModelHookContext,
) -> Result<(), Rejection> {
    let estimate = |messages: &[Message]| {
        ContextBudget::estimate(&state.config.model, messages, &state.tool_defs)
    };
    let Some(mut budget) = estimate(&ctx.messages) else {
        return Ok(());
    };
    if budget.fits() {
        return Ok(());
    }
    if limits.summary_blocked || state.config.runtime.compaction.is_none() {
        return Err(Rejection::Disabled);
    }
    if state.config.context.is_none() && !limits.reduction_used && !state.config.hooks.is_empty() {
        limits.reduction_used = true;
        let reduced = tokio::select! {
            biased;
            () = state.cancel.cancelled() => return Err(Rejection::Cancelled),
            ok = crate::hook::runner::shrink_context(
                &state.config.hooks, ctx, budget.available(), primary(subs)
            ) => ok,
        };
        if !reduced {
            return Err(Rejection::HookBlocked);
        }
        budget = estimate(&ctx.messages).ok_or(Rejection::Disabled)?;
    }

    // Only replace a uniquely identifiable history. Never replay a hook or
    // summarize the original if the host redacted material for this attempt.
    if base.is_empty() {
        return Err(Rejection::NoSafeBoundary);
    }
    let mut matches = ctx
        .messages
        .windows(base.len())
        .enumerate()
        .filter(|(_, w)| *w == base.as_slice());
    let (at, _) = matches.next().ok_or(Rejection::HookBlocked)?;
    if matches.next().is_some() {
        return Err(Rejection::HookBlocked);
    }
    if budget.fits() {
        return Ok(());
    }
    if limits.summary_used {
        return Err(Rejection::AttemptLimit);
    }
    limits.summary_used = true;
    let used = budget.messages;
    // Account for ephemeral hook input and keyed instructions only on the
    // ordinary request. The summary request has its own independent budget.
    let extra = if ctx.messages.len() == state.log.messages().len() {
        0
    } else {
        used.saturating_sub(super::context_budget::tokens(state.log.messages()))
    };
    budget.window = budget.window.saturating_sub(extra);
    if budget.available() == 0 {
        return Err(Rejection::ProtectedTooLarge);
    }
    if state.config.context.as_ref().is_some_and(|c| !c.granted()) {
        return Err(Rejection::HookBlocked);
    }
    let prepared = prepare_compaction(state, subs, budget, used).await?;
    if state.config.context.as_ref().is_some_and(|c| !c.granted()) {
        return Err(Rejection::HookBlocked);
    }
    let next = state
        .log
        .projection()
        .assemble(prepared.candidate.messages.clone());
    ctx.messages
        .splice(at..at + base.len(), next.iter().cloned());
    if !estimate(&ctx.messages).is_some_and(|b| b.fits()) {
        return Err(Rejection::CandidateTooLarge);
    }
    if state.cancel.is_cancelled() {
        return Err(Rejection::Cancelled);
    }
    *base = next;
    commit_compaction(state, subs, prepared, used).await;
    Ok(())
}

async fn dispatch_model_call(
    state: &AgentRunState,
    call_messages: &[Message],
    (message_id, guard): (&str, ResponseGuard),
    retry: u32,
    #[cfg(feature = "session-evidence")] capture: &mut Option<AttemptObservation>,
) -> Option<Result<ModelResponse, crate::model::ModelError>> {
    if state.cancel.is_cancelled() {
        return None;
    }
    let identity = ModelAttempt::new(
        state.run_id,
        state.log.step(),
        retry,
        AttemptPurpose::AgentStep,
    );
    #[cfg(feature = "session-evidence")]
    let attempt = start_evidence_attempt(state, call_messages, capture, identity);
    let (stream_tx, forward_task) = guard.stream_channel(
        &state.event_subs,
        message_id,
        #[cfg(feature = "session-evidence")]
        attempt.cloned(),
    );
    let provider = state.model.provider_name().to_string();
    let model = state.model.model_name().to_string();
    let start = Instant::now();
    let span = telemetry::model_complete_span(&provider, &model, true);
    let complete = state.model.complete(
        call_messages,
        &state.tool_defs,
        &state.config.model.options,
        Some(stream_tx),
    );
    #[cfg(feature = "session-evidence")]
    let complete = AttemptObservation::adapter_scope(attempt, complete);
    let raw_response = tokio::select! {
        biased;
        () = state.cancel.cancelled() => return None,
        response = identity.scope(complete).instrument(span) => response,
    };
    #[cfg(feature = "session-evidence")]
    if let Some(attempt) = attempt {
        attempt.returned(&raw_response);
    }
    let duration = start.elapsed();
    match &raw_response {
        Ok(response) => {
            telemetry::record_model_success(&provider, &model, duration, &response.usage)
        }
        Err(_) => telemetry::record_model_error(&provider, &model, duration),
    }
    // After the adapter returns, cancellation can stop the remaining stream
    // but must not erase the response's usage. Dropping the handle stops forwarding.
    tokio::select! {
        () = state.cancel.cancelled() => {}
        _ = forward_task => {}
    }
    Some(raw_response)
}

#[cfg(feature = "session-evidence")]
fn start_evidence_attempt<'a>(
    state: &AgentRunState,
    call_messages: &[Message],
    slot: &'a mut Option<AttemptObservation>,
    identity: ModelAttempt,
) -> Option<&'a AttemptObservation> {
    let evidence = state.evidence.as_ref()?;
    let step = state.log.step();
    let attempt = slot.insert(AttemptObservation::start(
        evidence,
        identity,
        state.model.as_ref(),
    ));
    evidence.record(
        state.run_id,
        step,
        EvidenceKind::ContextBasis {
            attempt_id: attempt.id,
            through_seq: state.log.next_seq() - 1,
            projection_order: state.config.hooks.is_empty()
                && !state.log.projection().has_instructions(),
        },
    );
    evidence.input(
        state.run_id,
        step,
        attempt.id,
        call_messages,
        &state.tool_defs,
        &state.config.model.options,
        None,
    );
    Some(attempt)
}

async fn apply_after_model_hooks(
    state: &mut AgentRunState,
    subs: &[EventSink],
    call_messages: Vec<Message>,
    mut response: ModelResponse,
) -> Option<ModelResponse> {
    let mut model_ctx = crate::hook::ModelHookContext {
        run_id: state.run_id,
        messages: call_messages,
        model_spec: state.config.model.spec.clone(),
        response: Some(response.content.clone()),
    };
    let action = tokio::select! {
        biased;
        // Return to the accounting boundary without accepting a partial rewrite.
        () = state.cancel.cancelled() => return Some(response),
        action = crate::hook::runner::run_after_model(
            &state.config.hooks, &mut model_ctx, primary(subs)
        ) => action,
    };
    if let crate::hook::HookAction::Abort(reason) = action {
        #[cfg(feature = "session-evidence")]
        if let Some(attempt) = &state.evidence_attempt {
            attempt.hook(HookDisposition::Rejected);
        }
        state.refresh_terminal_hook_ctx(state.log.step());
        crate::hook::runner::run_on_run_error(
            &state.config.hooks,
            &state.run_hook_ctx,
            &reason,
            primary(subs),
        )
        .await;
        emit_run_failed(state, subs, reason, RunFailureKind::Other).await;
        return None;
    }
    #[cfg(feature = "session-evidence")]
    if let Some(attempt) = &state.evidence_attempt {
        if let Some(modified) = model_ctx
            .response
            .as_deref()
            .filter(|_| !state.config.hooks.is_empty())
        {
            attempt.hook_result(&response.content, modified);
        } else {
            attempt.hook(HookDisposition::Accepted);
        }
    }
    // Read back any rewrite the hook applied to the response.
    if let Some(modified) = model_ctx.response.take() {
        response.content = modified;
    }
    Some(response)
}

async fn handle_model_error_or_retry(
    state: &mut AgentRunState,
    subs: &[EventSink],
    error: &crate::model::ModelError,
    retry_attempt: u32,
) -> bool {
    let diagnostic = error.diagnostic().map(crate::events::RunDiagnostic::Model);
    let class = super::retry::classify(error);
    let should_retry =
        super::retry::should_retry(&class, retry_attempt, &state.config.retry_policy);
    if should_retry {
        let Some(policy) = state.config.retry_policy.as_ref() else {
            return false;
        };
        let delay = super::retry::compute_delay(retry_attempt, error, policy);
        emit(
            subs,
            RuntimeEvent::ModelRetry {
                attempt: retry_attempt + 1,
                error: error.message.clone(),
                next_delay: delay,
                diagnostic: diagnostic.map(Box::new),
            },
        )
        .await;
        // A cancellation ends the wait; the next attempt then aborts.
        tokio::select! {
            () = tokio::time::sleep(delay) => {}
            () = state.cancel.cancelled() => {}
        }
        return true;
    }

    let error = error.to_string();
    state.refresh_terminal_hook_ctx(state.log.step());
    crate::hook::runner::run_on_run_error(
        &state.config.hooks,
        &state.run_hook_ctx,
        &error,
        primary(subs),
    )
    .await;
    emit_failure(state, subs, error, RunFailureKind::Other, diagnostic).await;
    false
}

struct PendingHandoff {
    tool_name: String,
    tool_use_id: String,
    result: crate::handoff::HandoffResult,
}

struct ParallelToolCall {
    requested_order: usize,
    tool_call: ToolCall,
    tool: Arc<dyn Tool>,
    metadata: ToolMetadata,
    input: Value,
    source_label: &'static str,
    max_output_tokens: Option<u64>,
}

struct ParallelToolResult {
    requested_order: usize,
    tool_call: ToolCall,
    source_label: &'static str,
    max_output_tokens: Option<u64>,
    result: Result<(ToolOutput, Instant), ToolError>,
}

struct ParallelExecutionContext {
    revoked: Option<Arc<std::sync::atomic::AtomicBool>>,
    run_id: RunId,
    run_depth: u32,
    event_tx: mpsc::Sender<RuntimeEvent>,
    event_subs: Vec<EventSink>,
    webhook_base_url: Option<String>,
    request_bus: RequestBus,
    child_registry: ChildRunRegistry,
    remaining_budget: BudgetConfig,
    parent_messages: Vec<Message>,
    cancel: CancelToken,
}

/// Stop without closing an approval whose persistence may be uncertain.
async fn stop_approval(
    state: &mut AgentRunState,
    error: crate::session::approval::ApprovalError,
) -> bool {
    state.finished = true;
    emit(
        &state.event_subs,
        RuntimeEvent::RunFailed {
            error: error.to_string(),
            kind: RunFailureKind::Other,
            diagnostic: None,
        },
    )
    .await;
    false
}

/// Execute one outer-loop iteration. Returns true to continue, false to stop.
async fn run_one_step(state: &mut AgentRunState) -> bool {
    let subs = state.event_subs.clone();
    if state.result_validator.is_none() && state.config.runtime.result_schema.is_some() {
        match result::prepare(&mut state.config) {
            Ok(validator) => state.result_validator = Some(validator),
            Err(reason) => {
                // The approval is still parked. Preserve it for a correctly
                // configured continuation before attempting any dispatch.
                if state.log.projection().approvals.current().is_some() {
                    return stop_approval(
                        state,
                        crate::session::approval::ApprovalError::Unsupported,
                    )
                    .await;
                }
                emit_run_failed(state, &subs, reason, RunFailureKind::Other).await;
                return false;
            }
        }
    }
    if state.log.projection().approvals.current().is_some() {
        match super::approval::prepare(state).await {
            Err(e) => return stop_approval(state, e).await,
            Ok(Some(call)) => {
                if !run_tool_and_handoff_phase(state, &subs, state.run_id, None, &[call]).await {
                    return false;
                }
            }
            Ok(None) => {
                if !checkpoint(state, &subs, Checkpoint::AfterToolResult).await {
                    return false;
                }
                end_step(state)
            }
        }
        return checkpoint(state, &subs, Checkpoint::StepEnd).await;
    }

    let step = state.log.step();
    let run_id = state.run_id;

    if !check_step_limits(state, &subs).await {
        return false;
    }
    state.log.append(SessionEventKind::StepStarted { step });
    #[cfg(feature = "session-evidence")]
    {
        state.evidence_attempt = None;
    }
    if !checkpoint(state, &subs, Checkpoint::StepStart).await {
        return false;
    }

    let mut limits = Preflight::default();
    let Some((response, guard)) = call_model_phase(state, &subs, &mut limits).await else {
        return false;
    };

    state.budget.record_model_call(&response.usage);
    telemetry::record_budget_usage(state.budget.usage(), state.budget.config());

    emit(
        &subs,
        RuntimeEvent::ModelCallCompleted {
            tokens: response.usage.clone(),
            option_adjustments: response.option_adjustments.clone(),
        },
    )
    .await;

    // The provider may have returned before cancellation arrived during a
    // hook or a blocked event send. Account for usage before closing the step.
    if guard.cancel.is_cancelled() {
        abort_run(state).await;
        return false;
    }
    if guard.validity.invalid() {
        end_step(state);
        emit_run_failed(
            state,
            &subs,
            "context revoked or expired before response acceptance",
            RunFailureKind::Other,
        )
        .await;
        return false;
    }
    if response.stop_reason == StopReason::ContextWindowExceeded {
        fail_context(
            state,
            &subs,
            "abnormal_stop_reason: ContextWindowExceeded".into(),
            None,
        )
        .await;
        return false;
    }
    if state.config.context.is_none()
        && !limits.summary_used
        && !compact_after_model(state, &subs, step, &response.usage).await
    {
        return false;
    }

    let mut tool_uses = Vec::new();
    let mut text_parts = Vec::new();

    for block in &response.content {
        match block {
            ContentBlock::ToolUse { id, name, input } => {
                tool_uses.push(ToolCall {
                    id: id.clone(),
                    name: name.clone(),
                    input: input.clone(),
                });
            }
            ContentBlock::Text(t) => {
                text_parts.push(t.clone());
            }
            _ => {}
        }
    }

    if let Err(failure) = turn::validate(state, &response.stop_reason, &tool_uses) {
        emit_failure(
            state,
            &subs,
            "invalid or incomplete tool calls",
            RunFailureKind::Other,
            Some(crate::events::RunDiagnostic::ToolBatch(failure)),
        )
        .await;
        return false;
    }
    match &response.stop_reason {
        StopReason::EndTurn | StopReason::MaxTokens if tool_uses.is_empty() => {
            return complete_response(state, response, text_parts.join("")).await;
        }
        // Other abnormal stops with no tool calls:
        // falling through to the tool phase would push an empty-content User
        // message and re-call the model on the same context until max_steps,
        // burning tokens and diluting the failure. Fail the run immediately
        // instead, through the same on_run_error path as step-limit failures.
        reason if tool_uses.is_empty() => {
            let error = format!("abnormal_stop_reason: {reason:?}");
            state.refresh_terminal_hook_ctx(step);
            crate::hook::runner::run_on_run_error(
                &state.config.hooks,
                &state.run_hook_ctx,
                &error,
                primary(&subs),
            )
            .await;
            emit_run_failed(state, &subs, error, RunFailureKind::Other).await;
            return false;
        }
        _ => {}
    }

    if !run_tool_and_handoff_phase(state, &subs, run_id, Some(&response), &tool_uses).await {
        return false;
    }
    checkpoint(state, &subs, Checkpoint::StepEnd).await
}

/// Only an accepted final reply may close the run. A pending correction
/// or durable follow-up can still require another step.
async fn complete_response(
    state: &mut AgentRunState,
    response: ModelResponse,
    text: String,
) -> bool {
    let subs = state.event_subs.clone();
    let step = state.log.step();
    let output = match state.result_validator.as_ref() {
        None => Value::String(text),
        Some(schema) => match result::accept(schema, &response.stop_reason, &text) {
            Some(value) => value,
            None => {
                end_step(state);
                emit_run_failed(
                    state,
                    &subs,
                    "invalid structured result",
                    RunFailureKind::Other,
                )
                .await;
                return false;
            }
        },
    };
    let stop_reason = response.stop_reason.clone();
    append_assistant_message(state, &response.content);
    end_step(state);
    finish_root(state, step, output, stop_reason).await
}

/// Both model and tool completion close their step before entering the same
/// correction, follow-up, persistence and terminal event path.
async fn finish_root(
    state: &mut AgentRunState,
    step: u32,
    output: Value,
    stop_reason: StopReason,
) -> bool {
    let subs = state.event_subs.clone();
    let terminal = || SessionEventKind::RunEnded {
        output: output.clone(),
        stop_reason: stop_reason.clone(),
    };
    let reliable = state.session.clone().filter(|b| b.store.reliable_inputs());
    if let Some(b) = &reliable {
        report_ledger(state, &subs).await;
        let result = async {
            let mut dirty = b.gate.dirty.lock().await;
            b.sync_inputs(&mut state.log, &mut dirty).await?;
            let done = super::input::corrections(&state.log).is_empty();
            if done {
                state.log.append(terminal());
            }
            write_locked(b, &mut state.log).await?;
            // Only choose the head after the predecessor has crossed flush.
            if done
                && !state.cancel.is_cancelled()
                && super::input::follow_up(&mut state.log, false)
            {
                write_locked(b, &mut state.log).await?;
                return Ok(false);
            }
            Ok::<_, SessionError>(done)
        }
        .await;
        match result {
            Ok(done) => {
                #[cfg(feature = "session-evidence")]
                record_durable_through(state);
                if !done {
                    return true;
                }
            }
            Err(_) => {
                // The commit may already be visible. Never append a second outcome.
                state.finished = true;
                emit(
                    &subs,
                    RuntimeEvent::RunFailed {
                        error: "session completion unconfirmed".into(),
                        kind: RunFailureKind::Other,
                        diagnostic: None,
                    },
                )
                .await;
                return false;
            }
        }
    }
    state.refresh_terminal_hook_ctx(step);
    crate::hook::runner::run_on_run_end(&state.config.hooks, &state.run_hook_ctx, primary(&subs))
        .await;
    if reliable.is_none() {
        state.log.append(terminal());
        persist_terminal(state).await;
    }
    state.finished = true;
    emit(
        &subs,
        RuntimeEvent::RunCompleted {
            output,
            stop_reason,
        },
    )
    .await;
    false
}

/// Closes the current step in the log.
fn end_step(state: &mut AgentRunState) {
    let step = state.log.step();
    state.log.append(SessionEventKind::StepEnded {
        step,
        budget_used: state.budget.usage().clone(),
    });
}

/// Records the results in `tool_results` not yet in `logged`, except `held`.
/// Returns whether any were recorded.
fn log_landed_results(
    log: &mut SessionLog,
    tool_results: &[ContentBlock],
    logged: &mut HashSet<String>,
    held: Option<&str>,
) -> bool {
    let mut recorded = false;
    for block in tool_results {
        let ContentBlock::ToolResult {
            tool_use_id,
            content,
        } = block
        else {
            continue;
        };
        if Some(tool_use_id.as_str()) == held || logged.contains(tool_use_id) {
            continue;
        }
        log.append(SessionEventKind::ToolResult {
            tool_use_id: tool_use_id.clone(),
            content: content.clone(),
        });
        logged.insert(tool_use_id.clone());
        recorded = true;
    }
    recorded
}

/// Records tool-result blocks; consecutive results project into one user
/// message after the assistant message that requested them.
fn append_tool_results(log: &mut SessionLog, results: Vec<ContentBlock>) {
    for block in results {
        match block {
            ContentBlock::ToolResult {
                tool_use_id,
                content,
            } => {
                log.append(SessionEventKind::ToolResult {
                    tool_use_id,
                    content,
                });
            }
            other => {
                log.append(SessionEventKind::UserMessage {
                    content: vec![other],
                });
            }
        }
    }
}

struct PreparedCompaction {
    candidate: compaction::Candidate,
    #[cfg(feature = "session-evidence")]
    observation: Option<CompactionObservation>,
}

async fn prepare_compaction(
    state: &AgentRunState,
    subs: &[EventSink],
    budget: ContextBudget,
    used: u64,
) -> Result<PreparedCompaction, Rejection> {
    #[cfg(feature = "session-evidence")]
    let mut observation = state.evidence.clone().map(|e| {
        CompactionObservation::new(e, state.run_id, state.log.step(), state.log.next_seq() - 1)
    });
    let request = compaction::Request {
        config: &state.config,
        model: &state.model,
        history: state.log.messages(),
        tx: primary(subs),
        run_id: state.run_id,
        step: state.log.step(),
        budget,
        used,
    };
    let result = tokio::select! {
        biased;
        ()=state.cancel.cancelled()=>None,
        result=compaction::prepare(request,#[cfg(feature="session-evidence")] observation.as_mut())=>Some(result),
    };
    #[cfg(feature = "session-evidence")]
    if let Some(obs) = &observation {
        obs.finish(result.is_none());
    }
    let candidate = result.ok_or(Rejection::Cancelled)??;
    Ok(PreparedCompaction {
        candidate,
        #[cfg(feature = "session-evidence")]
        observation,
    })
}

async fn commit_compaction(
    state: &mut AgentRunState,
    subs: &[EventSink],
    prepared: PreparedCompaction,
    used: u64,
) {
    let candidate = prepared.candidate;
    let event = candidate.event();
    let _applied = state.log.append(SessionEventKind::Compacted {
        messages: candidate.messages,
    });
    #[cfg(feature = "session-evidence")]
    if let Some(obs) = prepared.observation {
        obs.applied(_applied);
    }
    state.last_compaction_step = Some(state.log.step());
    telemetry::record_context_compaction(
        candidate.removed,
        used.saturating_sub(u64::from(candidate.summary_tokens)),
    );
    emit(subs, event).await;
}

async fn compact_after_model(
    state: &mut AgentRunState,
    subs: &[EventSink],
    step: u32,
    usage: &crate::model::TokenUsage,
) -> bool {
    if !compaction::due(
        &state.config,
        state.last_compaction_step,
        step,
        usage,
        state.log.messages().len(),
    ) {
        return true;
    }
    let Some(budget) = ContextBudget::estimate(&state.config.model, &[], &state.tool_defs) else {
        return true;
    };
    match prepare_compaction(state, subs, budget, usage.input_tokens).await {
        Err(Rejection::Cancelled) => {
            abort_run(state).await;
            return false;
        }
        Ok(prepared) => {
            let messages = state
                .log
                .projection()
                .assemble(prepared.candidate.messages.clone());
            if ContextBudget::estimate(&state.config.model, &messages, &state.tool_defs)
                .is_some_and(|b| b.fits())
            {
                commit_compaction(state, subs, prepared, usage.input_tokens).await;
            }
        }
        Err(reason) => {
            emit(
                subs,
                RuntimeEvent::RuntimeWarning {
                    message: format!("context compaction skipped: {reason:?}"),
                },
            )
            .await
        }
    }
    true
}

fn append_assistant_message(state: &mut AgentRunState, content: &[ContentBlock]) {
    let _event = state.log.append(SessionEventKind::AssistantMessage {
        content: content.to_vec(),
    });
    #[cfg(feature = "session-evidence")]
    if let Some(attempt) = &state.evidence_attempt {
        attempt.event(_event);
        attempt.content(EvidenceField::CommittedResponse, content);
    }
}

#[allow(clippy::too_many_lines)] // justified: mechanical extraction of existing tool dispatch flow; narrower helpers follow in later refactors
async fn run_tool_and_handoff_phase(
    state: &mut AgentRunState,
    subs: &[EventSink],
    run_id: RunId,
    response: Option<&ModelResponse>,
    tool_uses: &[ToolCall],
) -> bool {
    if let Some(c) = &state.config.context {
        let forks = tool_uses.iter().any(|call| {
            state
                .registry
                .get(&call.name)
                .is_some_and(|t| t.needs_parent_context())
        });
        if !c.granted() || (forks && !c.allow_fork) {
            emit_run_failed(
                state,
                subs,
                "parent context unavailable for tool dispatch",
                RunFailureKind::Other,
            )
            .await;
            return false;
        }
    }
    let continuing = response.is_none();
    if let Some(response) = response {
        append_assistant_message(state, &response.content);
    }

    let mut completion = BatchCompletion::default();
    let mut tool_results = Vec::new();
    let mut handoff_triggered = false;
    let mut pending_handoff: Option<PendingHandoff> = None;

    if let Some(parallel_results) =
        run_parallel_tool_batch_if_allowed(state, subs, run_id, tool_uses, &mut completion).await
    {
        let Some(parallel_results) = parallel_results else {
            return false;
        };
        // Canonical tool-result message: `Role::User` + ToolResult blocks, same
        // as the serial/handoff paths (Anthropic convention; the OpenAI-dialect
        // chat adapter converts ToolResult blocks to wire `role:"tool"`).
        let output = completion.output(state, &parallel_results, tool_uses.len(), continuing);
        append_tool_results(&mut state.log, parallel_results);
        return finish_tool_step(state, subs, output).await;
    }

    // Results are recorded as they land, so a checkpoint before the next
    // dispatch carries them. The handoff tool's result is held back: a failed
    // transition replaces it in `apply_pending_handoff`.
    let mut logged: HashSet<String> = HashSet::new();
    for tool_call in tool_uses {
        let held = pending_handoff.as_ref().map(|h| h.tool_use_id.as_str());
        if log_landed_results(&mut state.log, &tool_results, &mut logged, held)
            && !checkpoint(state, subs, Checkpoint::AfterToolResult).await
        {
            return false;
        }
        // No new dispatch after a cancellation; the remaining calls are
        // closed as aborted before dispatch.
        if state.cancel.is_cancelled() {
            abort_run(state).await;
            return false;
        }
        if let Some(error) = deferred_tool_exposure_error(state, &tool_call.name) {
            emit(
                subs,
                RuntimeEvent::ToolCallFailed {
                    tool: tool_call.name.clone(),
                    error: error.clone(),
                },
            )
            .await;
            tool_results.push(ContentBlock::ToolResult {
                tool_use_id: tool_call.id.clone(),
                content: tool_error_result(&error),
            });
            continue;
        }

        let tool = match state.registry.get(&tool_call.name) {
            Some(t) => t,
            None => {
                let error = if state.unfiltered_registry.contains(&tool_call.name) {
                    ToolError::fatal("tool not allowed").with_code("NOT_ALLOWED")
                } else {
                    ToolError::fatal(format!("tool '{}' not found", tool_call.name))
                        .with_code("NOT_FOUND")
                };
                emit(
                    subs,
                    RuntimeEvent::ToolCallFailed {
                        tool: tool_call.name.clone(),
                        error: error.clone(),
                    },
                )
                .await;
                tool_results.push(ContentBlock::ToolResult {
                    tool_use_id: tool_call.id.clone(),
                    content: tool_error_result(&error),
                });
                continue;
            }
        };

        let tool_meta = tool.metadata().clone();
        let source_label = match &tool_meta.source {
            crate::tool::ToolSource::Builtin => "builtin",
            crate::tool::ToolSource::InProcess => "in_process",
            crate::tool::ToolSource::McpServer { .. } => "mcp_server",
            crate::tool::ToolSource::Skill { .. } => "skill",
        };

        // before_tool runs BEFORE approval so that approval (and execution) act on
        // the final, hook-modified input — never the pre-modification input.
        let mut tool_hook_ctx = crate::hook::ToolHookContext {
            run_id,
            tool_name: tool_call.name.clone(),
            tool_input: tool_call.input.clone(),
            tool_metadata: tool_meta.clone(),
            tool_output: None,
        };
        if !continuing {
            match crate::hook::runner::run_before_tool(
                &state.config.hooks,
                &mut tool_hook_ctx,
                primary(subs),
            )
            .await
            {
                crate::hook::HookAction::Skip => {
                    tool_results.push(ContentBlock::ToolResult {
                        tool_use_id: tool_call.id.clone(),
                        content: tool_skipped_by_hook_result(),
                    });
                    state.budget.record_tool_call();
                    continue;
                }
                crate::hook::HookAction::Reject(reason) => {
                    let error = ToolError::fatal(reason).with_code("HOOK_REJECTED");
                    tool_results.push(ContentBlock::ToolResult {
                        tool_use_id: tool_call.id.clone(),
                        content: tool_error_result(&error),
                    });
                    state.budget.record_tool_call();
                    continue;
                }
                crate::hook::HookAction::Abort(reason) => {
                    emit_run_failed(state, subs, reason, RunFailureKind::Other).await;
                    return false;
                }
                crate::hook::HookAction::Continue => {}
            }
        }
        let tool_input = tool_hook_ctx.tool_input;

        // Effective call carries the hook-modified input for approval / started events.
        let effective_call = ToolCall {
            id: tool_call.id.clone(),
            name: tool_call.name.clone(),
            input: tool_input.clone(),
        };

        if (continuing || effective_call.input != tool_call.input)
            && !turn::accepts_input(tool.input_schema(), &effective_call.input)
        {
            emit_run_failed(
                state,
                subs,
                "invalid tool input before dispatch",
                RunFailureKind::Other,
            )
            .await;
            return false;
        }
        let decision = decide_permission(state, tool.as_ref(), &effective_call);
        emit(
            subs,
            RuntimeEvent::PermissionDecided {
                tool_call_id: effective_call.id.clone(),
                tool: effective_call.name.clone(),
                decision: decision.clone(),
            },
        )
        .await;
        match decision {
            PermissionDecision::Deny { reason, .. } => {
                let error =
                    ToolError::fatal(format!("tool call denied by permission policy: {reason}"))
                        .with_code(PERMISSION_DENIED);
                tool_results.push(ContentBlock::ToolResult {
                    tool_use_id: tool_call.id.clone(),
                    content: tool_error_result(&error),
                });
                continue;
            }
            PermissionDecision::Ask { basis } if !continuing => {
                if state.config.durable_approval.is_some() {
                    let parked = super::approval::park(state, &effective_call).await;
                    state.finished = true;
                    match parked {
                        Ok(request) => emit(subs, RuntimeEvent::RequestOpened { request }).await,
                        Err(e) => {
                            emit(
                                subs,
                                RuntimeEvent::RunFailed {
                                    error: e.to_string(),
                                    kind: RunFailureKind::Other,
                                    diagnostic: None,
                                },
                            )
                            .await
                        }
                    }
                    return false;
                }
                let approval_context = approval_context_for(tool.metadata());
                let permission = json!({
                    "effects": tool.metadata().effects,
                    "basis": basis,
                });
                let ask = ApprovalAsk {
                    kind: RequestKind::TOOL_APPROVAL,
                    context: approval_context,
                    permission: Some(permission),
                };
                let resolution = await_tool_approval(state, subs, &effective_call, ask).await;
                if !resolution.is_approved() {
                    tool_results.push(ContentBlock::ToolResult {
                        tool_use_id: tool_call.id.clone(),
                        content: tool_error_result(&approval_refused_error(&resolution)),
                    });
                    continue;
                }
                remember_session_grant(state, &effective_call, &resolution);
            }
            _ => {}
        }

        if let Some(max) = state.config.budget.max_tool_calls {
            if state.budget.usage().tool_calls_used >= max {
                let error =
                    ToolError::fatal("tool call budget exceeded").with_code("BUDGET_EXCEEDED");
                emit(
                    subs,
                    RuntimeEvent::ToolCallFailed {
                        tool: tool_call.name.clone(),
                        error: error.clone(),
                    },
                )
                .await;
                tool_results.push(ContentBlock::ToolResult {
                    tool_use_id: tool_call.id.clone(),
                    content: tool_error_result(&error),
                });
                continue;
            }
        }
        state.budget.record_tool_call();

        let metadata_timeout = tool_meta.timeout;
        let max_output_tokens = tool_meta.max_output_tokens;
        let mut attempt = 1;
        let result = loop {
            if attempt > 1 {
                if let Some(max) = state.config.budget.max_tool_calls {
                    if state.budget.usage().tool_calls_used >= max {
                        let error = ToolError::fatal("tool call budget exceeded")
                            .with_code("BUDGET_EXCEEDED");
                        emit(
                            subs,
                            RuntimeEvent::ToolCallFailed {
                                tool: tool_call.name.clone(),
                                error: error.clone(),
                            },
                        )
                        .await;
                        break Err(error);
                    }
                }
            }
            if attempt > 1 {
                state.budget.record_tool_call();
            }

            if state.config.context.as_ref().is_some_and(|c| !c.granted()) {
                emit_run_failed(
                    state,
                    subs,
                    "context revoked before tool",
                    RunFailureKind::Other,
                )
                .await;
                return false;
            }
            if continuing && attempt == 1 {
                if let Err(e) = super::approval::dispatch(state).await {
                    return stop_approval(state, e).await;
                }
                report_ledger(state, subs).await;
            } else if attempt == 1 {
                state.log.append(SessionEventKind::ToolDispatched {
                    tool_use_id: effective_call.id.clone(),
                    tool_name: effective_call.name.clone(),
                    args_summary: summarize_args(&effective_call.input),
                });
                let point = Checkpoint::BeforeDispatch {
                    side_effect: tool_meta.effects.has_side_effects(),
                };
                if !checkpoint(state, subs, point).await {
                    return false;
                }
            }
            // ToolCallStarted fires for each committed execution attempt, after
            // before_tool, approval, and budget checks all pass.
            emit(
                subs,
                RuntimeEvent::ToolCallStarted {
                    tool: tool_call.name.clone(),
                    metadata: tool_meta.clone(),
                    input: tool_input.clone(),
                },
            )
            .await;

            let _tool_span = telemetry::tool_execute_span(&tool_call.name, source_label);

            if state.config.context.as_ref().is_some_and(|c| !c.granted()) {
                emit_run_failed(
                    state,
                    subs,
                    "context revoked after checkpoint",
                    RunFailureKind::Other,
                )
                .await;
                return false;
            }
            let parent_messages = if tool.needs_parent_context() {
                state.log.messages().to_vec()
            } else {
                vec![]
            };
            let ctx = ToolContext {
                run_id,
                run_depth: state.config.runtime.run_depth,
                tool_call_id: tool_call.id.clone(),
                event_tx: Some(primary(subs).clone()),
                event_subs: subs.to_vec(),
                webhook_base_url: state.webhook_runtime.as_ref().map(|rt| rt.base_url.clone()),
                request_bus: state.request_bus.clone(),
                child_registry: state.child_registry.clone(),
                remaining_budget: state.budget.remaining_config(),
                parent_messages,
                cancel: state.cancel.clone(),
            };

            let start_time = Instant::now();
            let execute_fut = async {
                let execute_fut = tool.execute(tool_input.clone(), &ctx);
                if let Some(timeout) = metadata_timeout {
                    match tokio::time::timeout(timeout, execute_fut).await {
                        Ok(result) => (result, false),
                        Err(_) => (
                            Err(ToolError::transient("tool execution timed out")
                                .with_code("TIMEOUT")),
                            true,
                        ),
                    }
                } else {
                    (execute_fut.await, false)
                }
            };
            // An interruptible call is dropped on cancellation (the ledger
            // closes it); any other call runs to completion.
            let outcome = if state.config.runtime.is_interruptible(tool.as_ref()) {
                let cancel = state.cancel.clone();
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => None,
                    outcome = execute_fut => Some(outcome),
                }
            } else {
                Some(execute_fut.await)
            };
            let Some((attempt_result, timed_out)) = outcome else {
                abort_run(state).await;
                return false;
            };

            match attempt_result {
                Ok(output) => break Ok((output, start_time)),
                Err(error) => {
                    let duration = start_time.elapsed();
                    emit(
                        subs,
                        RuntimeEvent::ToolCallFailed {
                            tool: tool_call.name.clone(),
                            error: error.clone(),
                        },
                    )
                    .await;
                    if timed_out {
                        telemetry::record_tool_timeout(&tool_call.name, source_label, duration);
                    } else {
                        telemetry::record_tool_error(&tool_call.name, source_label, duration);
                    }

                    if !should_retry_tool_error(&error, attempt) || state.cancel.is_cancelled() {
                        break Err(error);
                    }

                    let next_attempt = attempt + 1;
                    if let Some(max) = state.config.budget.max_tool_calls {
                        if state.budget.usage().tool_calls_used >= max {
                            let budget_error = ToolError::fatal("tool call budget exceeded")
                                .with_code("BUDGET_EXCEEDED");
                            emit(
                                subs,
                                RuntimeEvent::ToolCallFailed {
                                    tool: tool_call.name.clone(),
                                    error: budget_error.clone(),
                                },
                            )
                            .await;
                            break Err(budget_error);
                        }
                    }

                    if error.retry == RetryHint::Caution {
                        let context = ApprovalContext::RetryAfterFailure {
                            attempt: next_attempt,
                            previous_error: error.clone(),
                        };
                        let ask = ApprovalAsk {
                            kind: RequestKind::RETRY_APPROVAL,
                            context,
                            permission: None,
                        };
                        let resolution =
                            await_tool_approval(state, subs, &effective_call, ask).await;
                        if !resolution.is_approved() {
                            break Err(error);
                        }
                    }

                    let next_delay = tool_retry_delay(next_attempt);
                    emit(
                        subs,
                        RuntimeEvent::ToolCallRetry {
                            tool: tool_call.name.clone(),
                            attempt: next_attempt,
                            previous_error: error,
                            next_delay,
                        },
                    )
                    .await;
                    tokio::select! {
                        () = tokio::time::sleep(next_delay) => {}
                        () = state.cancel.cancelled() => {}
                    }
                    attempt = next_attempt;
                }
            }
        };

        if let Ok((output, _)) = &result {
            completion.observe(tool_results.len(), output, max_output_tokens);
        }
        match result {
            Ok((
                ToolOutput::Immediate(value) | ToolOutput::Complete { receipt: value, .. },
                start_time,
            )) => {
                let mut value = value;
                if let Some(max_tokens) = max_output_tokens {
                    value = truncate_output(value, max_tokens);
                }
                if state.config.runtime.tool_search_enabled && tool_call.name == "search_tools" {
                    append_searched_tool_defs(&mut state.tool_defs, &value);
                }
                let duration = start_time.elapsed();
                emit(
                    subs,
                    RuntimeEvent::ToolCallCompleted {
                        tool: tool_call.name.clone(),
                        output: value.clone(),
                        duration,
                    },
                )
                .await;
                telemetry::record_tool_success(&tool_call.name, source_label, duration);
                tool_results.push(ContentBlock::ToolResult {
                    tool_use_id: tool_call.id.clone(),
                    content: value,
                });
                if let Err(reason) = finalize_after_tool(
                    &state.config.hooks,
                    subs,
                    run_id,
                    &tool_call.name,
                    &tool_input,
                    &tool_meta,
                    &mut tool_results,
                )
                .await
                {
                    emit_run_failed(state, subs, reason, RunFailureKind::Other).await;
                    return false;
                }
            }
            Ok((
                ToolOutput::Structured {
                    model_output,
                    details,
                    external_usage,
                },
                start_time,
            )) => {
                if let Some(usage) = external_usage {
                    state.budget.record_external_usage(&usage);
                }
                let mut model_output = model_output;
                let mut details = details;
                if let Some(max_tokens) = max_output_tokens {
                    model_output = truncate_output(model_output, max_tokens);
                    details = truncate_output(details, max_tokens);
                }
                let duration = start_time.elapsed();
                emit(
                    subs,
                    RuntimeEvent::ToolCallCompleted {
                        tool: tool_call.name.clone(),
                        output: details,
                        duration,
                    },
                )
                .await;
                telemetry::record_tool_success(&tool_call.name, source_label, duration);
                tool_results.push(ContentBlock::ToolResult {
                    tool_use_id: tool_call.id.clone(),
                    content: model_output,
                });
                if let Err(reason) = finalize_after_tool(
                    &state.config.hooks,
                    subs,
                    run_id,
                    &tool_call.name,
                    &tool_input,
                    &tool_meta,
                    &mut tool_results,
                )
                .await
                {
                    emit_run_failed(state, subs, reason, RunFailureKind::Other).await;
                    return false;
                }
            }
            Ok((ToolOutput::Handoff(result), _start_time)) => {
                if handoff_triggered {
                    let error = ToolError::fatal("Only one handoff per turn is allowed")
                        .with_code("HANDOFF_ALREADY_TRIGGERED");
                    tool_results.push(ContentBlock::ToolResult {
                        tool_use_id: tool_call.id.clone(),
                        content: tool_error_result(&error),
                    });
                } else {
                    handoff_triggered = true;
                    tool_results.push(ContentBlock::ToolResult {
                        tool_use_id: tool_call.id.clone(),
                        content: json!({"result": result.transfer_message}),
                    });
                    pending_handoff = Some(PendingHandoff {
                        tool_name: tool_call.name.clone(),
                        tool_use_id: tool_call.id.clone(),
                        result: *result,
                    });
                }
                if let Err(reason) = finalize_after_tool(
                    &state.config.hooks,
                    subs,
                    run_id,
                    &tool_call.name,
                    &tool_input,
                    &tool_meta,
                    &mut tool_results,
                )
                .await
                {
                    emit_run_failed(state, subs, reason, RunFailureKind::Other).await;
                    return false;
                }
                continue;
            }
            Ok((ToolOutput::AsyncJob(handle), start_time)) => {
                emit(
                    subs,
                    RuntimeEvent::AsyncToolStarted {
                        tool: tool_call.name.clone(),
                        job_id: handle.job_id.clone(),
                    },
                )
                .await;

                let cancel = state.cancel.clone();
                let async_result = tokio::select! {
                    biased;
                    () = cancel.cancelled() => abandoned_async_job_result(),
                    value = poll_async_job(
                        primary(subs),
                        &tool_call.name,
                        &handle,
                        start_time,
                        &state.webhook_runtime,
                    ) => value,
                };

                let duration = start_time.elapsed();
                if async_result.get("error").is_some() {
                    telemetry::record_tool_error(&tool_call.name, source_label, duration);
                } else {
                    telemetry::record_tool_success(&tool_call.name, source_label, duration);
                }
                tool_results.push(ContentBlock::ToolResult {
                    tool_use_id: tool_call.id.clone(),
                    content: async_result,
                });
                if let Err(reason) = finalize_after_tool(
                    &state.config.hooks,
                    subs,
                    run_id,
                    &tool_call.name,
                    &tool_input,
                    &tool_meta,
                    &mut tool_results,
                )
                .await
                {
                    emit_run_failed(state, subs, reason, RunFailureKind::Other).await;
                    return false;
                }
            }
            Err(e) => {
                // Tools can report out-of-band spend on the error path too
                // (agent-as-tool child runs); fold it like the success path.
                if let Some(usage) = &e.external_usage {
                    state.budget.record_external_usage(usage);
                }
                if let Err(reason) = record_repeated_failure(state, subs, &tool_call.name, &e).await
                {
                    emit_run_failed(state, subs, reason, RunFailureKind::Other).await;
                    return false;
                }
                tool_results.push(ContentBlock::ToolResult {
                    tool_use_id: tool_call.id.clone(),
                    content: tool_error_result(&e),
                });
                if let Err(reason) = finalize_after_tool(
                    &state.config.hooks,
                    subs,
                    run_id,
                    &tool_call.name,
                    &tool_input,
                    &tool_meta,
                    &mut tool_results,
                )
                .await
                {
                    emit_run_failed(state, subs, reason, RunFailureKind::Other).await;
                    return false;
                }
            }
        }
    }

    let held = pending_handoff.as_ref().map(|h| h.tool_use_id.as_str());
    if log_landed_results(&mut state.log, &tool_results, &mut logged, held)
        && !checkpoint(state, subs, Checkpoint::AfterToolResult).await
    {
        return false;
    }
    let Some(pending_handoff) = pending_handoff else {
        let output = completion.output(state, &tool_results, tool_uses.len(), continuing);
        return finish_tool_step(state, subs, output).await;
    };
    let unlogged: Vec<ContentBlock> = tool_results
        .into_iter()
        .filter(|block| !matches!(block, ContentBlock::ToolResult { tool_use_id, .. } if logged.contains(tool_use_id)))
        .collect();
    apply_pending_handoff(state, subs, run_id, pending_handoff, unlogged).await;

    true
}

async fn finish_tool_step(
    state: &mut AgentRunState,
    subs: &[EventSink],
    output: Option<Value>,
) -> bool {
    let step = state.log.step();
    end_step(state);
    let Some(output) = output else {
        return true;
    };
    if state.cancel.is_cancelled() {
        abort_run(state).await;
        return false;
    }
    if state
        .config
        .context
        .as_ref()
        .is_some_and(|context| !context.granted())
    {
        emit_run_failed(
            state,
            subs,
            "context revoked before tool completion",
            RunFailureKind::Other,
        )
        .await;
        return false;
    }
    if !check_budget(state, subs, step).await {
        return false;
    }
    finish_root(state, step, output, StopReason::EndTurn).await
}

async fn apply_pending_handoff(
    state: &mut AgentRunState,
    subs: &[EventSink],
    run_id: RunId,
    pending_handoff: PendingHandoff,
    mut tool_results: Vec<ContentBlock>,
) {
    // Process pending handoff: prepare the next state first, then swap it in.
    let PendingHandoff {
        tool_name,
        tool_use_id,
        result: handoff_result,
    } = pending_handoff;
    let previous_agent = state.config.name.clone();
    let new_agent = handoff_result.target_agent.name.clone();
    let handoff_input = json!({"tool": tool_name});

    // The history the handoff filter sees includes the held-back results.
    let mut preview = state.log.clone();
    append_tool_results(&mut preview, tool_results.clone());
    let handoff_history = preview.messages().to_vec();

    let transition = prepare_handoff_transition(
        state,
        handoff_result,
        handoff_history,
        handoff_input.clone(),
    )
    .await;

    let transition = match transition {
        Ok(transition) => transition,
        Err(error) => {
            emit(
                subs,
                RuntimeEvent::ToolCallFailed {
                    tool: tool_name,
                    error: error.clone(),
                },
            )
            .await;
            replace_tool_result(&mut tool_results, &tool_use_id, tool_error_result(&error));
            append_tool_results(&mut state.log, tool_results);
            end_step(state);
            return;
        }
    };

    crate::hook::runner::run_on_handoff(
        &state.config.hooks,
        &crate::hook::HandoffHookContext {
            run_id,
            previous_agent: previous_agent.clone(),
            new_agent: new_agent.clone(),
            handoff_input,
        },
        primary(subs),
    )
    .await;

    emit(
        subs,
        RuntimeEvent::AgentUpdated {
            previous_agent,
            new_agent: new_agent.clone(),
        },
    )
    .await;

    append_tool_results(&mut state.log, tool_results);
    state.log.append(SessionEventKind::Handoff {
        from_agent: state.config.name.clone(),
        to_agent: new_agent.clone(),
        messages: transition.messages,
        budget_used: transition.budget.usage().clone(),
    });
    state.registry = transition.registry;
    state.tool_defs = transition.tool_defs;
    state.budget = transition.budget;
    state.run_hook_ctx.agent_name = new_agent;
    state.config = transition.config;
    state.result_validator = None;
    if state.session.is_some() {
        state.log.append(SessionEventKind::ExecutionDescribed {
            fingerprint: crate::session::inspection::ExecutionDescription::effective(
                &state.config,
                state.model.as_ref(),
                &state.registry,
            ),
        });
    }
    end_step(state);
}

async fn prepare_handoff_transition(
    state: &AgentRunState,
    handoff_result: crate::handoff::HandoffResult,
    history: Vec<Message>,
    handoff_input: Value,
) -> Result<PreparedHandoffTransition, ToolError> {
    if state
        .config
        .context
        .as_ref()
        .is_some_and(|p| !p.granted() || !p.allow_fork)
        || !super::context::check_history(&handoff_result.target_agent, Some(&state.log))
    {
        return Err(
            ToolError::fatal("context unavailable for handoff").with_code("CONTEXT_FORBIDDEN")
        );
    }
    let new_agent_prompt = handoff_result.target_agent.system_prompt.clone();
    let mut next_messages = handoff_result
        .apply_filter(history, handoff_input)
        .await
        .map_err(|error| ToolError::fatal(error.to_string()).with_code("HANDOFF_FILTER_FAILED"))?;

    // The filter sees the full history, but only the target agent supplies
    // system messages to its model. Steering may appear anywhere in history.
    next_messages.retain(|message| message.role != Role::System);
    next_messages.insert(
        0,
        Message {
            role: Role::System,
            content: vec![ContentBlock::Text(new_agent_prompt)],
        },
    );

    let mut new_config = handoff_result.target_agent;
    // A handoff changes the worker, but the caller still awaits the same root.
    if let Some(root) = &state.config.runtime.result_schema {
        if new_config
            .runtime
            .result_schema
            .as_ref()
            .is_some_and(|target| target != root)
        {
            return Err(ToolError::fatal("incompatible handoff result schema")
                .with_code("HANDOFF_RESULT_SCHEMA_CONFLICT"));
        }
        new_config.runtime.result_schema = Some(root.clone());
    }
    let mut next_registry = ToolRegistry::new();
    for handoff in new_config.handoffs.drain(..) {
        let tool: Arc<dyn Tool> = Arc::new(crate::tool::handoff_tool::HandoffTool::new(handoff));
        next_registry.register(tool).map_err(|error| {
            ToolError::fatal(format!("failed to build handoff registry: {error}"))
                .with_code("HANDOFF_REGISTRY_FAILED")
        })?;
    }
    let next_registry = next_registry.filter_by_allowed(&new_config.runtime.allowed_tools);
    next_registry.validate_metadata_links().map_err(|error| {
        ToolError::fatal(format!("tool metadata validation failed: {error}"))
            .with_code("TOOL_METADATA_VALIDATION_FAILED")
    })?;
    let tool_defs = next_registry.list();

    let new_budget = if new_config.budget.max_tokens.is_none()
        && new_config.budget.max_tool_calls.is_none()
        && new_config.budget.max_duration.is_none()
        && new_config.budget.max_cost_usd.is_none()
    {
        state.budget.remaining_config()
    } else {
        new_config.budget.clone()
    };
    let budget = BudgetGuard::new(new_budget);

    Ok(PreparedHandoffTransition {
        messages: next_messages,
        config: new_config,
        registry: next_registry,
        tool_defs,
        budget,
    })
}

fn replace_tool_result(tool_results: &mut [ContentBlock], tool_use_id: &str, content: Value) {
    for block in tool_results {
        if let ContentBlock::ToolResult {
            tool_use_id: existing,
            content: existing_content,
        } = block
        {
            if existing == tool_use_id {
                *existing_content = content;
                return;
            }
        }
    }
}

// ── Utility helpers ──────────────────────────────────────────────────────────

fn run_failed_stop_reason(kind: Option<RunFailureKind>) -> Option<String> {
    kind.map(crate::run::supervisor::format_run_failed_stop_reason)
}

async fn emit_run_failed(
    state: &mut AgentRunState,
    subs: &[EventSink],
    error: impl Into<String>,
    kind: RunFailureKind,
) {
    emit_failure(state, subs, error, kind, None).await;
}

async fn emit_failure(
    state: &mut AgentRunState,
    subs: &[EventSink],
    error: impl Into<String>,
    kind: RunFailureKind,
    diagnostic: Option<crate::events::RunDiagnostic>,
) {
    if state.finished {
        return;
    }
    state.finished = true;
    let error = error.into();
    state.last_failure = Some(kind);
    // A retryable worker exit does not settle its work.
    let restarting=state.session.as_ref().is_some_and(|b|b.store.reliable_inputs() &&
        super::supervisor::is_restartable_run_failure(kind) && !state.cancel.is_cancelled() &&
        matches!(state.config.supervision_strategy,super::config::SupervisionStrategy::Restart{max_retries}
            if b.gate.restarts.load(std::sync::atomic::Ordering::Relaxed) < max_retries));
    if !restarting {
        state.log.append(SessionEventKind::RunFailed {
            error: error.clone(),
            kind,
        });
    }
    persist_terminal(state).await;
    emit(
        subs,
        RuntimeEvent::RunFailed {
            error,
            kind,
            diagnostic: diagnostic.map(Box::new),
        },
    )
    .await;
}

async fn emit(subs: &[EventSink], event: RuntimeEvent) {
    crate::events::deliver_to_subscribers(subs, event).await;
}

fn primary(subs: &[EventSink]) -> &mpsc::Sender<RuntimeEvent> {
    subs.first()
        .expect("event_subs always has at least one subscriber")
        .sender()
}

/// Runs the permission decision point for `call`.
fn decide_permission(
    state: &AgentRunState,
    tool: &dyn Tool,
    call: &ToolCall,
) -> PermissionDecision {
    let metadata = tool.metadata();
    let permission_call = PermissionCall {
        tool_name: &call.name,
        input: &call.input,
        effects: &metadata.effects,
        subject: tool.permission_subject(&call.input),
    };
    state.config.runtime.decide(
        &permission_call,
        metadata,
        &state.log.projection().eligible_grants,
    )
}

/// Records a session-scoped approval so later identical calls are allowed.
fn remember_session_grant(
    state: &mut AgentRunState,
    call: &ToolCall,
    resolution: &RequestResolution,
) {
    if let RequestResolution::Responded { response } = resolution {
        if response.scope == ApprovalScope::Session {
            state.log.append(SessionEventKind::PermissionGranted {
                tool_name: call.name.clone(),
                key: grant_key(&call.name, &call.input),
            });
        }
    }
}

fn approval_context_for(meta: &ToolMetadata) -> ApprovalContext {
    match &meta.execution_mode {
        ToolExecutionMode::Commit { draft_tool } => ApprovalContext::CommitToolCall {
            draft_tool: draft_tool.clone(),
        },
        ToolExecutionMode::Draft { .. } | ToolExecutionMode::Normal => {
            ApprovalContext::InitialToolCall
        }
    }
}

fn tool_source_label(source: &ToolSource) -> &'static str {
    match source {
        ToolSource::Builtin => "builtin",
        ToolSource::InProcess => "in_process",
        ToolSource::McpServer { .. } => "mcp_server",
        ToolSource::Skill { .. } => "skill",
    }
}

/// Runs the step's tool calls as one parallel batch when every call is
/// eligible. `None`: not eligible, run them serially. `Some(None)`: the run
/// failed. `Some(Some(results))`: results in requested order.
async fn run_parallel_tool_batch_if_allowed(
    state: &mut AgentRunState,
    subs: &[EventSink],
    run_id: RunId,
    tool_uses: &[ToolCall],
    completion: &mut BatchCompletion,
) -> Option<Option<Vec<ContentBlock>>> {
    if state.config.runtime.tool_execution_policy != ToolExecutionPolicy::ParallelSafe
        || tool_uses.len() < 2
        || !state.config.hooks.is_empty()
        || state.config.retry_policy.is_some()
    {
        return None;
    }
    if let Some(max) = state.config.budget.max_tool_calls {
        if state.budget.usage().tool_calls_used + tool_uses.len() as u32 > max {
            return None;
        }
    }

    let mut calls = Vec::with_capacity(tool_uses.len());
    let mut decisions = Vec::with_capacity(tool_uses.len());
    for (idx, tool_call) in tool_uses.iter().enumerate() {
        if deferred_tool_exposure_error(state, &tool_call.name).is_some() {
            return None;
        }
        let tool = state.registry.get(&tool_call.name)?;
        let metadata = tool.metadata().clone();
        if metadata.effects.has_side_effects()
            || metadata.parallelism != ToolParallelism::ParallelSafe
        {
            return None;
        }
        let decision = decide_permission(state, tool.as_ref(), tool_call);
        if !decision.is_allow() {
            return None;
        }
        decisions.push(decision);
        let source_label = tool_source_label(&metadata.source);
        calls.push(ParallelToolCall {
            requested_order: idx,
            tool_call: tool_call.clone(),
            tool,
            metadata: metadata.clone(),
            input: tool_call.input.clone(),
            source_label,
            max_output_tokens: metadata.max_output_tokens,
        });
    }

    for (call, decision) in calls.iter().zip(decisions) {
        emit(
            subs,
            RuntimeEvent::PermissionDecided {
                tool_call_id: call.tool_call.id.clone(),
                tool: call.tool_call.name.clone(),
                decision,
            },
        )
        .await;
    }
    let batch_id = format!("tool_batch_{}", uuid::Uuid::new_v4());
    emit(
        subs,
        RuntimeEvent::ToolCallBatchStarted {
            batch_id: batch_id.clone(),
            tool_count: calls.len(),
        },
    )
    .await;
    if state.config.context.as_ref().is_some_and(|c| !c.granted()) {
        emit_run_failed(
            state,
            subs,
            "context revoked before batch",
            RunFailureKind::Other,
        )
        .await;
        return Some(None);
    }
    for call in &calls {
        state.budget.record_tool_call();
        state.log.append(SessionEventKind::ToolDispatched {
            tool_use_id: call.tool_call.id.clone(),
            tool_name: call.tool_call.name.clone(),
            args_summary: summarize_args(&call.input),
        });
        emit(
            subs,
            RuntimeEvent::ToolCallBatchItemStarted {
                batch_id: batch_id.clone(),
                tool: call.tool_call.name.clone(),
                requested_order: call.requested_order,
            },
        )
        .await;
    }

    if !checkpoint(
        state,
        subs,
        Checkpoint::BeforeDispatch { side_effect: false },
    )
    .await
    {
        return Some(None);
    }

    let interruptible_batch = calls
        .iter()
        .all(|call| state.config.runtime.is_interruptible(call.tool.as_ref()));
    let mut pending = FuturesUnordered::new();
    for call in calls {
        let event_tx = primary(subs).clone();
        let webhook_base_url = state.webhook_runtime.as_ref().map(|rt| rt.base_url.clone());
        let request_bus = state.request_bus.clone();
        let child_registry = state.child_registry.clone();
        let remaining_budget = state.budget.remaining_config();
        let parent_messages = if call.tool.needs_parent_context() {
            state.log.messages().to_vec()
        } else {
            vec![]
        };
        pending.push(execute_parallel_tool_call(
            call,
            ParallelExecutionContext {
                revoked: state.config.context.as_ref().map(|c| c.revoked.clone()),
                run_id,
                run_depth: state.config.runtime.run_depth,
                event_tx,
                event_subs: subs.to_vec(),
                webhook_base_url,
                request_bus,
                child_registry,
                remaining_budget,
                parent_messages,
                cancel: state.cancel.clone(),
            },
        ));
    }

    let mut ordered_results: Vec<Option<ContentBlock>> = vec![None; tool_uses.len()];
    let mut completion_order = 0;
    let cancel = state.cancel.clone();
    loop {
        // The batch is dropped on cancellation only if every call in it is
        // interruptible; otherwise it runs to completion.
        let next = if interruptible_batch {
            tokio::select! {
                biased;
                () = cancel.cancelled() => {
                    drop(pending);
                    abort_run(state).await;
                    return Some(None);
                }
                next = pending.next() => next,
            }
        } else {
            pending.next().await
        };
        let Some(result) = next else {
            break;
        };
        completion_order += 1;
        let requested_order = result.requested_order;
        let tool_name = result.tool_call.name.clone();
        emit(
            subs,
            RuntimeEvent::ToolCallBatchItemCompleted {
                batch_id: batch_id.clone(),
                tool: tool_name.clone(),
                requested_order,
                completion_order,
            },
        )
        .await;
        if let Ok((output, _)) = &result.result {
            completion.observe(requested_order, output, result.max_output_tokens);
        }
        let content = finalize_parallel_tool_result(state, subs, result).await;
        ordered_results[requested_order] = Some(content);
    }

    Some(Some(
        ordered_results
            .into_iter()
            .flatten()
            .collect::<Vec<ContentBlock>>(),
    ))
}

async fn execute_parallel_tool_call(
    call: ParallelToolCall,
    parallel_ctx: ParallelExecutionContext,
) -> ParallelToolResult {
    let ctx = ToolContext {
        run_id: parallel_ctx.run_id,
        run_depth: parallel_ctx.run_depth,
        tool_call_id: call.tool_call.id.clone(),
        event_tx: Some(parallel_ctx.event_tx.clone()),
        event_subs: parallel_ctx.event_subs.clone(),
        webhook_base_url: parallel_ctx.webhook_base_url,
        request_bus: parallel_ctx.request_bus,
        child_registry: parallel_ctx.child_registry,
        remaining_budget: parallel_ctx.remaining_budget,
        parent_messages: parallel_ctx.parent_messages,
        cancel: parallel_ctx.cancel,
    };
    let _ = parallel_ctx
        .event_tx
        .send(RuntimeEvent::ToolCallStarted {
            tool: call.tool_call.name.clone(),
            metadata: call.metadata.clone(),
            input: call.input.clone(),
        })
        .await;
    let start_time = Instant::now();
    let execute_fut = call.tool.execute(call.input.clone(), &ctx);
    let result = if parallel_ctx
        .revoked
        .as_ref()
        .is_some_and(|f| f.load(std::sync::atomic::Ordering::Acquire))
    {
        Err(ToolError::fatal("context revoked before tool").with_code("CONTEXT_FORBIDDEN"))
    } else if let Some(timeout) = call.metadata.timeout {
        match tokio::time::timeout(timeout, execute_fut).await {
            Ok(result) => result.map(|output| (output, start_time)),
            Err(_) => Err(ToolError::transient("tool execution timed out").with_code("TIMEOUT")),
        }
    } else {
        execute_fut.await.map(|output| (output, start_time))
    };

    ParallelToolResult {
        requested_order: call.requested_order,
        tool_call: call.tool_call,
        source_label: call.source_label,
        max_output_tokens: call.max_output_tokens,
        result,
    }
}

async fn finalize_parallel_tool_result(
    state: &mut AgentRunState,
    subs: &[EventSink],
    result: ParallelToolResult,
) -> ContentBlock {
    match result.result {
        Ok((
            ToolOutput::Immediate(value) | ToolOutput::Complete { receipt: value, .. },
            start_time,
        )) => {
            let mut value = value;
            if let Some(max_tokens) = result.max_output_tokens {
                value = truncate_output(value, max_tokens);
            }
            let duration = start_time.elapsed();
            emit(
                subs,
                RuntimeEvent::ToolCallCompleted {
                    tool: result.tool_call.name.clone(),
                    output: value.clone(),
                    duration,
                },
            )
            .await;
            telemetry::record_tool_success(&result.tool_call.name, result.source_label, duration);
            ContentBlock::ToolResult {
                tool_use_id: result.tool_call.id,
                content: value,
            }
        }
        Ok((
            ToolOutput::Structured {
                model_output,
                details,
                external_usage,
            },
            start_time,
        )) => {
            if let Some(usage) = external_usage {
                state.budget.record_external_usage(&usage);
            }
            let mut model_output = model_output;
            let mut details = details;
            if let Some(max_tokens) = result.max_output_tokens {
                model_output = truncate_output(model_output, max_tokens);
                details = truncate_output(details, max_tokens);
            }
            let duration = start_time.elapsed();
            emit(
                subs,
                RuntimeEvent::ToolCallCompleted {
                    tool: result.tool_call.name.clone(),
                    output: details,
                    duration,
                },
            )
            .await;
            telemetry::record_tool_success(&result.tool_call.name, result.source_label, duration);
            ContentBlock::ToolResult {
                tool_use_id: result.tool_call.id,
                content: model_output,
            }
        }
        Ok((ToolOutput::AsyncJob(handle), start_time)) => {
            emit(
                subs,
                RuntimeEvent::AsyncToolStarted {
                    tool: result.tool_call.name.clone(),
                    job_id: handle.job_id.clone(),
                },
            )
            .await;
            let cancel = state.cancel.clone();
            let async_result = tokio::select! {
                biased;
                () = cancel.cancelled() => abandoned_async_job_result(),
                value = poll_async_job(
                    primary(subs),
                    &result.tool_call.name,
                    &handle,
                    start_time,
                    &state.webhook_runtime,
                ) => value,
            };
            let duration = start_time.elapsed();
            if async_result.get("error").is_some() {
                telemetry::record_tool_error(&result.tool_call.name, result.source_label, duration);
            } else {
                telemetry::record_tool_success(
                    &result.tool_call.name,
                    result.source_label,
                    duration,
                );
            }
            ContentBlock::ToolResult {
                tool_use_id: result.tool_call.id,
                content: async_result,
            }
        }
        Ok((ToolOutput::Handoff(_), _)) => {
            let error = ToolError::fatal("handoff tools cannot execute in parallel")
                .with_code("PARALLEL_HANDOFF");
            ContentBlock::ToolResult {
                tool_use_id: result.tool_call.id,
                content: tool_error_result(&error),
            }
        }
        Err(error) => {
            // Tools can report out-of-band spend on the error path too
            // (agent-as-tool child runs); fold it like the success path.
            if let Some(usage) = &error.external_usage {
                state.budget.record_external_usage(usage);
            }
            emit(
                subs,
                RuntimeEvent::ToolCallFailed {
                    tool: result.tool_call.name.clone(),
                    error: error.clone(),
                },
            )
            .await;
            telemetry::record_tool_error(
                &result.tool_call.name,
                result.source_label,
                Duration::default(),
            );
            ContentBlock::ToolResult {
                tool_use_id: result.tool_call.id,
                content: tool_error_result(&error),
            }
        }
    }
}

fn deferred_tool_exposure_error(state: &AgentRunState, tool_name: &str) -> Option<ToolError> {
    if !state.config.runtime.tool_search_enabled || tool_name == "search_tools" {
        return None;
    }
    if state.tool_defs.iter().any(|tool| tool.name == tool_name) {
        return None;
    }
    state.registry.contains(tool_name).then(|| {
        ToolError::fatal(format!(
            "tool '{tool_name}' is hidden until returned by search_tools"
        ))
        .with_code("NOT_EXPOSED")
        .with_next_step("call search_tools and retry after the tool schema is exposed")
    })
}

#[allow(clippy::too_many_arguments)] // justified: mirrors pre_start owned state needed to terminate startup cleanly
async fn fail_pre_start(
    myself: &ActorRef<AgentMsg>,
    event_subs: &[EventSink],
    run_id: RunId,
    config: AgentConfig,
    model: Arc<dyn ModelAdapter>,
    registry: ToolRegistry,
    request_bus: RequestBus,
    child_registry: ChildRunRegistry,
    run_hook_ctx: crate::hook::RunHookContext,
    error: String,
) -> AgentRunState {
    emit(
        event_subs,
        RuntimeEvent::RunFailed {
            error,
            kind: RunFailureKind::Other,
            diagnostic: None,
        },
    )
    .await;
    myself.cast(AgentMsg::RunStep).ok();
    failed_state(
        run_id,
        config,
        model,
        registry,
        request_bus,
        child_registry,
        event_subs.to_vec(),
        run_hook_ctx,
    )
}

#[allow(clippy::too_many_arguments)] // justified: mirrors AgentRunArgs fields for error recovery path
fn failed_state(
    run_id: RunId,
    config: AgentConfig,
    model: Arc<dyn ModelAdapter>,
    registry: ToolRegistry,
    request_bus: RequestBus,
    child_registry: ChildRunRegistry,
    event_subs: Vec<EventSink>,
    run_hook_ctx: crate::hook::RunHookContext,
) -> AgentRunState {
    AgentRunState {
        result_validator: None,
        run_id,
        config,
        model,
        unfiltered_registry: registry.clone(),
        registry,
        log: SessionLog::new(),
        session: None,
        #[cfg(feature = "session-evidence")]
        evidence: None,
        #[cfg(feature = "session-evidence")]
        evidence_attempt: None,
        tool_defs: vec![],
        budget: BudgetGuard::new(BudgetConfig {
            max_tokens: None,
            max_tool_calls: None,
            max_duration: None,
            max_cost_usd: None,
        }),
        last_compaction_step: None,
        cancel: CancelToken::new(),
        finished: true,
        run_hook_ctx,
        request_bus,
        child_registry,
        event_subs,
        webhook_runtime: None,
        repeated_failures: HashMap::new(),
        last_failure: Some(RunFailureKind::Other),
    }
}

#[cfg(test)]
mod history_clone_profile_tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum ClonePath {
        ModelCall { retry_count: usize },
        Handoff { input_filter: bool },
    }

    #[derive(Debug, PartialEq, Eq)]
    struct MessageHistoryCloneProfile {
        path: ClonePath,
        message_count: usize,
        content_bytes: usize,
        clone_count: usize,
        estimated_payload_bytes: usize,
    }

    fn profile_message_history_clones(
        messages: &[Message],
        path: ClonePath,
    ) -> MessageHistoryCloneProfile {
        let clone_count = match path {
            // One pre-step snapshot plus one hook/model-call clone per attempt.
            ClonePath::ModelCall { retry_count } => 1 + retry_count + 1,
            // The handoff phase clones state.messages. Input filters currently
            // receive an owned HandoffInputData and add one defensive clone.
            ClonePath::Handoff { input_filter } => 1 + usize::from(input_filter),
        };
        let content_bytes = message_content_bytes(messages);
        MessageHistoryCloneProfile {
            path,
            message_count: messages.len(),
            content_bytes,
            clone_count,
            estimated_payload_bytes: content_bytes * clone_count,
        }
    }

    fn message_content_bytes(messages: &[Message]) -> usize {
        messages
            .iter()
            .map(|message| {
                message
                    .content
                    .iter()
                    .map(content_block_payload_bytes)
                    .sum::<usize>()
            })
            .sum()
    }

    fn content_block_payload_bytes(block: &ContentBlock) -> usize {
        match block {
            ContentBlock::Text(text) => text.len(),
            ContentBlock::Thinking {
                text,
                signature,
                provider_details,
            } => {
                text.as_deref().map(str::len).unwrap_or(0)
                    + signature.as_deref().map(str::len).unwrap_or(0)
                    + provider_details
                        .as_ref()
                        .map(serde_json::to_string)
                        .transpose()
                        .unwrap_or_default()
                        .map(|value| value.len())
                        .unwrap_or(0)
            }
            ContentBlock::ToolUse { id, name, input } => {
                id.len() + name.len() + serde_json::to_string(input).unwrap_or_default().len()
            }
            ContentBlock::ToolResult {
                tool_use_id,
                content,
            } => tool_use_id.len() + serde_json::to_string(content).unwrap_or_default().len(),
            // v0.9.10 multimodal variants — payload is the encoded source +
            // (for Video) a few small numeric fields. Approximate via the
            // source size; tests using this helper only care about relative
            // magnitudes for compaction triggering, not exact bytes.
            ContentBlock::Image { source, detail } => {
                media_source_bytes(source) + detail.as_deref().map(str::len).unwrap_or(0)
            }
            ContentBlock::Video {
                source,
                fps: _,
                detail,
                max_long_side_pixel: _,
            } => media_source_bytes(source) + detail.as_deref().map(str::len).unwrap_or(0),
            ContentBlock::Audio { source } => media_source_bytes(source),
            ContentBlock::MidConvSystem(text) => text.len(),
            _ => 0,
        }
    }

    fn media_source_bytes(source: &orchest_protocol::MediaSource) -> usize {
        match source {
            orchest_protocol::MediaSource::Url { url } => url.len(),
            orchest_protocol::MediaSource::Base64 { media_type, data } => {
                media_type.len() + data.len()
            }
            _ => 0,
        }
    }

    fn representative_history(message_count: usize, payload_bytes: usize) -> Vec<Message> {
        (0..message_count)
            .map(|idx| Message {
                role: if idx == 0 { Role::System } else { Role::User },
                content: vec![ContentBlock::Text("x".repeat(payload_bytes))],
            })
            .collect()
    }

    #[test]
    fn message_history_clone_profile_records_model_retry_and_handoff_paths() {
        let history = representative_history(64, 1024);

        let model_call =
            profile_message_history_clones(&history, ClonePath::ModelCall { retry_count: 0 });
        let one_retry =
            profile_message_history_clones(&history, ClonePath::ModelCall { retry_count: 1 });
        let handoff = profile_message_history_clones(
            &history,
            ClonePath::Handoff {
                input_filter: false,
            },
        );
        let handoff_filter =
            profile_message_history_clones(&history, ClonePath::Handoff { input_filter: true });

        eprintln!("message history clone profile:");
        for profile in [&model_call, &one_retry, &handoff, &handoff_filter] {
            eprintln!(
                "path={:?} messages={} content_bytes={} clone_count={} estimated_payload_bytes={}",
                profile.path,
                profile.message_count,
                profile.content_bytes,
                profile.clone_count,
                profile.estimated_payload_bytes
            );
        }

        assert_eq!(model_call.message_count, 64);
        assert_eq!(model_call.content_bytes, 64 * 1024);
        assert_eq!(model_call.clone_count, 2);
        assert_eq!(one_retry.clone_count, 3);
        assert_eq!(handoff.clone_count, 1);
        assert_eq!(handoff_filter.clone_count, 2);
        assert_eq!(one_retry.estimated_payload_bytes, 64 * 1024 * 3);
    }
}
