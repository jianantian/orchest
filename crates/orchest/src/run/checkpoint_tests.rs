//! Session checkpoint and resume-boundary tests (v2.0 issue 002).

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::*;
use crate::events::RuntimeEvent;
use crate::model::{
    ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
    RequestOptions, Role, StopReason, StreamEvent, TokenUsage,
};
use crate::session::{
    summarize_args, CheckpointPolicy, InMemorySessionStore, SessionEvent, SessionEventKind,
    SessionLog, SessionMeta, SessionStore,
};
use crate::tool::registry::ToolRegistry;
use crate::tool::{
    Approval, JsonSchema, Tool, ToolCall, ToolContext, ToolDef, ToolEffect, ToolEffects, ToolError,
    ToolMetadata, ToolOutput,
};

/// What the scripted model does on one call.
#[derive(Clone)]
pub(super) enum Turn {
    CallTool {
        id: &'static str,
        name: &'static str,
    },
    Answer,
    Crash,
}

/// A model that plays `turns` in order and records the messages of every
/// call.
pub(super) struct ScriptedModel {
    attempts: Mutex<Vec<ModelAttempt>>,
    turns: Vec<Turn>,
    calls: AtomicUsize,
    seen: Mutex<Vec<Vec<Message>>>,
}

impl ScriptedModel {
    pub(super) fn new(turns: Vec<Turn>) -> Arc<Self> {
        Arc::new(Self {
            attempts: Mutex::default(),
            turns,
            calls: AtomicUsize::new(0),
            seen: Mutex::new(Vec::new()),
        })
    }

    pub(super) fn seen(&self) -> Vec<Vec<Message>> {
        self.seen.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl ModelAdapter for ScriptedModel {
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
        _tools: &[ToolDef],
        _options: &RequestOptions,
        _tx: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        self.attempts
            .lock()
            .unwrap()
            .push(ModelAttempt::current().unwrap());
        self.seen.lock().unwrap().push(messages.to_vec());
        let index = self.calls.fetch_add(1, Ordering::SeqCst);
        let usage = TokenUsage {
            input_tokens: 10,
            output_tokens: 5,
            ..Default::default()
        };
        match self.turns.get(index).cloned().unwrap_or(Turn::Answer) {
            Turn::Crash => panic!("simulated crash"),
            Turn::Answer => Ok(ModelResponse {
                content: vec![ContentBlock::Text("done".into())],
                usage,
                stop_reason: StopReason::EndTurn,
                option_adjustments: vec![],
            }),
            Turn::CallTool { id, name } => Ok(ModelResponse {
                content: vec![ContentBlock::ToolUse {
                    id: id.into(),
                    name: name.into(),
                    input: json!({"path": "a.txt"}),
                }],
                usage,
                stop_reason: StopReason::ToolUse,
                option_adjustments: vec![],
            }),
        }
    }
}

/// A tool that records, each time it runs, whether its own dispatch marker
/// was already readable from the store.
struct ProbeTool {
    name: &'static str,
    metadata: ToolMetadata,
    store: Arc<InMemorySessionStore>,
    session_id: &'static str,
    runs: AtomicU32,
    marker_durable: Mutex<Vec<bool>>,
}

impl ProbeTool {
    fn new(
        name: &'static str,
        side_effect: bool,
        store: &Arc<InMemorySessionStore>,
        session_id: &'static str,
    ) -> Arc<Self> {
        Arc::new(Self {
            name,
            metadata: ToolMetadata {
                effects: if side_effect {
                    ToolEffects::of([ToolEffect::WriteWorkspace])
                } else {
                    ToolEffects::READ_ONLY
                },
                approval: Approval::Never,
                ..ToolMetadata::default()
            },
            store: Arc::clone(store),
            session_id,
            runs: AtomicU32::new(0),
            marker_durable: Mutex::new(Vec::new()),
        })
    }
}

#[async_trait::async_trait]
impl Tool for ProbeTool {
    fn name(&self) -> &str {
        self.name
    }
    fn description(&self) -> &str {
        "probe"
    }
    fn input_schema(&self) -> &JsonSchema {
        &Value::Null
    }
    fn output_schema(&self) -> Option<&JsonSchema> {
        None
    }
    fn metadata(&self) -> &ToolMetadata {
        &self.metadata
    }
    async fn execute(&self, _input: Value, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        let stored = self.store.read(self.session_id, 1).await.unwrap();
        let durable = stored.iter().any(|e| {
            matches!(&e.kind, SessionEventKind::ToolDispatched { tool_use_id, .. } if *tool_use_id == ctx.tool_call_id)
        });
        self.marker_durable.lock().unwrap().push(durable);
        Ok(ToolOutput::Immediate(json!("ok")))
    }
}

fn config(store: &Arc<InMemorySessionStore>, session_id: &str) -> AgentConfig {
    let mut config = AgentConfig::builder("checkpoint-agent", "mock")
        .system_prompt("system")
        .max_steps(10)
        .build()
        .unwrap()
        .with_session_store(Arc::clone(store) as Arc<dyn SessionStore>, session_id);
    config.supervision_strategy = SupervisionStrategy::Stop;
    config
}

async fn drain(handle: RunHandle, mut rx: EventReceiver) -> Vec<RuntimeEvent> {
    let mut events = Vec::new();
    while let Some(event) = rx.recv().await {
        events.push(event);
    }
    handle.wait().await;
    events
}

async fn stored(store: &InMemorySessionStore, session_id: &str) -> Vec<SessionEvent> {
    store.read(session_id, 1).await.unwrap()
}

pub(super) fn tool_result_code(messages: &[Message], tool_use_id: &str) -> Option<String> {
    messages
        .iter()
        .flat_map(|m| &m.content)
        .find_map(|b| match b {
            ContentBlock::ToolResult {
                tool_use_id: id,
                content,
            } if id == tool_use_id => Some(content["error"]["code"].as_str()?.to_string()),
            _ => None,
        })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn side_effect_marker_is_durable_before_dispatch() {
    let store = Arc::new(InMemorySessionStore::new());
    let write = ProbeTool::new("write", true, &store, "marker");
    let read = ProbeTool::new("read", false, &store, "marker");
    let mut registry = ToolRegistry::new();
    registry.register(write.clone()).unwrap();
    registry.register(read.clone()).unwrap();
    let model = ScriptedModel::new(vec![
        Turn::CallTool {
            id: "w1",
            name: "write",
        },
        Turn::CallTool {
            id: "r1",
            name: "read",
        },
        Turn::Answer,
    ]);

    let (handle, rx) = AgentRun::start(config(&store, "marker"), "go".into(), model, registry);
    drain(handle, rx).await;

    assert_eq!(*write.marker_durable.lock().unwrap(), vec![true]);
    assert_eq!(
        *read.marker_durable.lock().unwrap(),
        vec![false],
        "every_step does not flush before a read-only dispatch"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_tool_flushes_before_every_dispatch_and_records_the_policy() {
    let store = Arc::new(InMemorySessionStore::new());
    let read = ProbeTool::new("read", false, &store, "every-tool");
    let mut registry = ToolRegistry::new();
    registry.register(read.clone()).unwrap();
    let model = ScriptedModel::new(vec![
        Turn::CallTool {
            id: "r1",
            name: "read",
        },
        Turn::Answer,
    ]);
    let mut cfg = config(&store, "every-tool");
    cfg.checkpoint_policy = CheckpointPolicy::EveryTool;

    let (handle, rx) = AgentRun::start(cfg, "go".into(), model, registry);
    drain(handle, rx).await;

    assert_eq!(*read.marker_durable.lock().unwrap(), vec![true]);
    let meta = store.get_meta("every-tool").await.unwrap().unwrap();
    assert_eq!(meta.checkpoint_policy, CheckpointPolicy::EveryTool);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn crash_mid_step_resumes_at_the_last_step_boundary() {
    let store = Arc::new(InMemorySessionStore::new());
    let write = ProbeTool::new("write", true, &store, "crash-step");
    let mut registry = ToolRegistry::new();
    registry.register(write.clone()).unwrap();
    // Step 0 runs the tool; step 1 crashes inside the model call.
    let model = ScriptedModel::new(vec![
        Turn::CallTool {
            id: "w1",
            name: "write",
        },
        Turn::Crash,
    ]);
    let (handle, rx) = AgentRun::start(
        config(&store, "crash-step"),
        "go".into(),
        model,
        registry.clone(),
    );
    drain(handle, rx).await;

    let before = SessionLog::from_events(stored(&store, "crash-step").await).unwrap();
    assert_eq!(before.projection().open_step, Some(1));
    let boundary_messages = before.messages().to_vec();
    let boundary_budget = before.projection().budget_used.clone();

    let model2 = ScriptedModel::new(vec![Turn::Answer]);
    let (handle2, rx2) = AgentRun::resume(config(&store, "crash-step"), model2.clone(), registry)
        .await
        .unwrap();
    drain(handle2, rx2).await;

    assert_eq!(model2.seen()[0], boundary_messages);
    assert_eq!(write.runs.load(Ordering::SeqCst), 1, "no tool runs again");
    let after = SessionLog::from_events(stored(&store, "crash-step").await).unwrap();
    let kinds: Vec<&SessionEventKind> = after.events()[before.events().len()..]
        .iter()
        .map(|e| &e.kind)
        .collect();
    assert!(matches!(
        kinds[0],
        SessionEventKind::StepInterrupted { step: 1 }
    ));
    assert!(matches!(kinds[1], SessionEventKind::RunStarted { .. }));
    assert!(matches!(
        kinds[2],
        SessionEventKind::ExecutionDescribed { .. }
    ));
    assert!(matches!(
        kinds[3],
        SessionEventKind::StepStarted { step: 1 }
    ));
    assert!(after.projection().budget_used.tokens_used > boundary_budget.tokens_used);
}

/// Seeds a session whose open step requested `call` and, if `dispatched`,
/// recorded its dispatch marker before the crash.
async fn seed_open_step(store: &InMemorySessionStore, session_id: &str, dispatched: bool) {
    let call = ToolCall {
        id: "w1".into(),
        name: "write".into(),
        input: json!({"path": "a.txt"}),
    };
    let mut log = SessionLog::new();
    log.append(SessionEventKind::RunStarted {
        run_id: RunId::new(),
        agent_name: "checkpoint-agent".into(),
    });
    log.append(SessionEventKind::UserMessage {
        content: vec![ContentBlock::Text("go".into())],
    });
    log.append(SessionEventKind::StepStarted { step: 0 });
    log.append(SessionEventKind::AssistantMessage {
        content: vec![ContentBlock::ToolUse {
            id: call.id.clone(),
            name: call.name.clone(),
            input: call.input.clone(),
        }],
    });
    if dispatched {
        log.append(SessionEventKind::ToolDispatched {
            tool_use_id: call.id.clone(),
            tool_name: call.name.clone(),
            args_summary: summarize_args(&call.input),
        });
    }
    store
        .put_meta(&SessionMeta::new(session_id, "checkpoint-agent"))
        .await
        .unwrap();
    store.append(session_id, log.events()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn crash_before_dispatch_closes_the_call_as_not_started() {
    let store = Arc::new(InMemorySessionStore::new());
    seed_open_step(&store, "not-started", false).await;
    let write = ProbeTool::new("write", true, &store, "not-started");
    let mut registry = ToolRegistry::new();
    registry.register(write.clone()).unwrap();

    let model = ScriptedModel::new(vec![Turn::Answer]);
    let (handle, rx) = AgentRun::resume(config(&store, "not-started"), model.clone(), registry)
        .await
        .unwrap();
    drain(handle, rx).await;

    assert_eq!(write.runs.load(Ordering::SeqCst), 0);
    let first = &model.seen()[0];
    assert_eq!(
        tool_result_code(first, "w1").as_deref(),
        Some("TOOL_NOT_STARTED")
    );
    assert_eq!(first.last().map(|m| m.role), Some(Role::User));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn crash_after_dispatch_closes_the_call_as_outcome_unknown() {
    let store = Arc::new(InMemorySessionStore::new());
    seed_open_step(&store, "unknown", true).await;
    let write = ProbeTool::new("write", true, &store, "unknown");
    let mut registry = ToolRegistry::new();
    registry.register(write.clone()).unwrap();

    let model = ScriptedModel::new(vec![Turn::Answer]);
    let (handle, rx) = AgentRun::resume(config(&store, "unknown"), model.clone(), registry)
        .await
        .unwrap();
    drain(handle, rx).await;

    assert_eq!(write.runs.load(Ordering::SeqCst), 0, "never re-run");
    assert_eq!(
        tool_result_code(&model.seen()[0], "w1").as_deref(),
        Some("TOOL_OUTCOME_UNKNOWN")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_after_run_end_projects_the_same_history() {
    let store = Arc::new(InMemorySessionStore::new());
    let model = ScriptedModel::new(vec![Turn::Answer]);
    let (handle, rx) = AgentRun::start(
        config(&store, "ended"),
        "go".into(),
        model,
        ToolRegistry::new(),
    );
    drain(handle, rx).await;
    let before = SessionLog::from_events(stored(&store, "ended").await).unwrap();

    let model2 = ScriptedModel::new(vec![Turn::Answer]);
    let (handle2, rx2) =
        AgentRun::resume(config(&store, "ended"), model2.clone(), ToolRegistry::new())
            .await
            .unwrap();
    drain(handle2, rx2).await;

    assert_eq!(model2.seen()[0], before.messages());
    let after = SessionLog::from_events(stored(&store, "ended").await).unwrap();
    assert!(
        !after.events()[before.events().len()..]
            .iter()
            .any(|e| matches!(e.kind, SessionEventKind::StepInterrupted { .. })),
        "a closed log needs no repair"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn abort_records_a_terminal_event() {
    struct BlockingModel;
    #[async_trait::async_trait]
    impl ModelAdapter for BlockingModel {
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
            _messages: &[Message],
            _tools: &[ToolDef],
            _options: &RequestOptions,
            _tx: Option<mpsc::Sender<StreamEvent>>,
        ) -> Result<ModelResponse, ModelError> {
            Ok(ModelResponse {
                content: vec![ContentBlock::ToolUse {
                    id: format!("t{}", uuid::Uuid::new_v4()),
                    name: "missing".into(),
                    input: json!({}),
                }],
                usage: TokenUsage::default(),
                stop_reason: StopReason::ToolUse,
                option_adjustments: vec![],
            })
        }
    }

    let store = Arc::new(InMemorySessionStore::new());
    let mut cfg = config(&store, "aborted");
    cfg.runtime.max_steps = 1000;
    let (handle, mut rx) = AgentRun::start(
        cfg,
        "go".into(),
        Arc::new(BlockingModel),
        ToolRegistry::new(),
    );
    // Wait until the run is underway, then abort it.
    while let Some(event) = rx.recv().await {
        if matches!(event, RuntimeEvent::ModelCallCompleted { .. }) {
            break;
        }
    }
    handle.abort();
    while rx.recv().await.is_some() {}
    handle.wait().await;

    let log = SessionLog::from_events(stored(&store, "aborted").await).unwrap();
    assert!(matches!(
        log.events().last().map(|e| &e.kind),
        Some(SessionEventKind::RunAborted { .. })
    ));
}

#[cfg(feature = "session-evidence")]
#[tokio::test]
async fn local_evidence_survives_resume_without_reusing_attempt_identity() {
    use crate::session::evidence::{EvidenceKind, EvidenceLimits, EvidenceStore};

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("evidence.sqlite");
    let storage = Arc::new(InMemorySessionStore::new());
    let database = EvidenceStore::open(&path, EvidenceLimits::default())
        .await
        .unwrap();
    let capture = database.bind(storage.clone(), "observed");
    let cfg = config(&storage, "observed").with_session_evidence(capture.clone());
    let initial = ScriptedModel::new(vec![Turn::Crash]);
    let resumed = ScriptedModel::new(vec![Turn::Answer]);
    let (handle, rx) = AgentRun::start(
        cfg.clone(),
        "private prompt".into(),
        initial.clone(),
        ToolRegistry::new(),
    );
    drain(handle, rx).await;
    let (handle, rx) = AgentRun::resume(cfg, resumed.clone(), ToolRegistry::new())
        .await
        .unwrap();
    drain(handle, rx).await;

    capture.read(None, 64).await.unwrap();
    let reopened = EvidenceStore::open(&path, EvidenceLimits::default())
        .await
        .unwrap();
    let page = reopened
        .bind(storage.clone(), "observed")
        .read(None, 64)
        .await
        .unwrap();
    let starts: Vec<_> = page
        .records
        .iter()
        .filter_map(|record| match record.kind {
            EvidenceKind::AttemptStarted { attempt_id, .. } => {
                Some((record.worker_id, record.step, attempt_id))
            }
            _ => None,
        })
        .collect();
    assert_eq!(starts.len(), 2);
    assert_ne!(starts[0].0, starts[1].0);
    assert_eq!(starts[0].1, starts[1].1);
    assert_ne!(starts[0].2, starts[1].2);
    assert_eq!(starts[0].2, initial.attempts.lock().unwrap()[0].attempt_id);
    assert_eq!(starts[1].2, resumed.attempts.lock().unwrap()[0].attempt_id);
    assert!(!serde_json::to_string(&page.records)
        .unwrap()
        .contains("private prompt"));

    let (handle, rx) = AgentRun::start(
        config(&storage, "default-off"),
        "another prompt".into(),
        ScriptedModel::new(vec![Turn::Answer]),
        ToolRegistry::new(),
    );
    drain(handle, rx).await;
    assert!(reopened
        .bind(storage, "default-off")
        .read(None, 64)
        .await
        .unwrap()
        .records
        .is_empty());
}

#[cfg(feature = "session-evidence")]
#[tokio::test]
async fn evidence_attempt_identity_survives_supervisor_restart() {
    use crate::session::evidence::{EvidenceKind, EvidenceLimits, EvidenceStore};

    let folder = tempfile::tempdir().unwrap();
    let database = EvidenceStore::open(
        folder.path().join("evidence.sqlite"),
        EvidenceLimits::default(),
    )
    .await
    .unwrap();
    let storage = Arc::new(InMemorySessionStore::new());
    let capture = database.bind(storage.clone(), "restart");
    let mut cfg = config(&storage, "restart").with_session_evidence(capture.clone());
    cfg.supervision_strategy = SupervisionStrategy::Restart { max_retries: 1 };
    let model = ScriptedModel::new(vec![Turn::Crash, Turn::Answer]);
    let (run, events) = AgentRun::start(cfg, "prompt".into(), model.clone(), ToolRegistry::new());
    let live = drain(run, events).await;
    assert!(live
        .iter()
        .any(|event| matches!(event, RuntimeEvent::RunRestarted { .. })));

    let page = capture.read(None, 64).await.unwrap();
    let starts: Vec<_> = page
        .records
        .iter()
        .filter_map(|record| match record.kind {
            EvidenceKind::AttemptStarted {
                attempt_id,
                ordinal,
                ..
            } => Some((
                record.run_id,
                record.step,
                ordinal,
                record.worker_id,
                attempt_id,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(starts.len(), 2);
    assert_eq!(
        (starts[0].0, starts[0].1, starts[0].2),
        (starts[1].0, starts[1].1, starts[1].2)
    );
    assert_ne!(starts[0].3, starts[1].3);
    assert_ne!(starts[0].4, starts[1].4);
    let observed: Vec<_> = model
        .attempts
        .lock()
        .unwrap()
        .iter()
        .map(|a| a.attempt_id)
        .collect();
    assert_eq!(observed, [starts[0].4, starts[1].4]);
}

#[cfg(feature = "session-evidence")]
#[tokio::test]
async fn evidence_writer_contention_does_not_block_session_checkpoint_or_tool() {
    use crate::session::evidence::{EvidenceLimits, EvidenceStore};

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("evidence.sqlite");
    let limits = EvidenceLimits {
        queue_records: 1,
        ..EvidenceLimits::default()
    };
    let database = EvidenceStore::open(&path, limits).await.unwrap();
    let lock = rusqlite::Connection::open(&path).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();
    let storage = Arc::new(InMemorySessionStore::new());
    let capture = database.bind(storage.clone(), "busy");
    let tool = ProbeTool::new("write", true, &storage, "busy");
    let mut registry = ToolRegistry::new();
    registry.register(tool.clone()).unwrap();
    let cfg = config(&storage, "busy").with_session_evidence(capture.clone());
    let model = ScriptedModel::new(vec![
        Turn::CallTool {
            id: "call",
            name: "write",
        },
        Turn::Answer,
    ]);
    let (run, events) = AgentRun::start(cfg, "prompt".into(), model, registry);
    tokio::time::timeout(std::time::Duration::from_secs(2), drain(run, events))
        .await
        .unwrap();
    assert_eq!(*tool.marker_durable.lock().unwrap(), vec![true]);
    lock.execute_batch("ROLLBACK").unwrap();
    let reader = capture.authorize_attempts().await.unwrap();
    assert!(reader.read(None, 64).await.unwrap().observed_drops > 0);
}

#[tokio::test]
async fn steering_survives_compaction_and_resume() {
    let store = Arc::new(InMemorySessionStore::new());
    let id = "steering";
    let mut cfg = config(&store, id);
    cfg.model.spec.context_window_size = Some(4096);
    cfg.runtime.compaction = Some(CompactionConfig {
        threshold: 0.001,
        recent_messages: 1,
    });
    let msg = |role, text: &str| Message {
        role,
        content: vec![ContentBlock::Text(text.into())],
    };
    let steer = msg(Role::System, "legacy steer");
    let model = ScriptedModel::new(vec![]);
    let (run, rx) = AgentRun::start_with_messages(
        cfg,
        vec![
            msg(Role::User, "old"),
            msg(Role::Assistant, "previous"),
            steer.clone(),
        ],
        "new".into(),
        model.clone(),
        ToolRegistry::new(),
    );
    drain(run, rx).await;
    assert!(model.seen()[0].contains(&steer));
    assert_eq!(model.seen().len(), 2);
    let log = SessionLog::from_events(stored(&store, id).await).unwrap();
    assert!(log.messages().contains(&steer));
    let next = ScriptedModel::new(vec![]);
    let (run, rx) = AgentRun::resume(config(&store, id), next.clone(), ToolRegistry::new())
        .await
        .unwrap();
    drain(run, rx).await;
    assert_eq!(next.seen()[0], log.messages());
}

#[tokio::test]
async fn keyed_instructions_replay_without_entering_summary_or_handoff() {
    let store = Arc::new(InMemorySessionStore::new());
    let id = "instructions";
    store
        .put_meta(&SessionMeta::new(id, "checkpoint-agent"))
        .await
        .unwrap();
    let mut log = SessionLog::new();
    let msg = |role, text: &str| Message {
        role,
        content: vec![ContentBlock::Text(text.into())],
    };
    let change = |key: &str, text: Option<&str>| SessionEventKind::InstructionChanged {
        key: key.to_owned(),
        text: text.map(str::to_owned),
    };
    let system = msg(Role::System, "system");
    log.append_message(system.clone());
    log.append(change("scope", Some("scope A")));
    log.append(change("other", Some("independent")));
    log.append(change("scope", Some("scope B")));
    log.append_message(msg(Role::User, "old"));
    log.append_message(msg(Role::Assistant, "done"));
    let corrections = [msg(Role::User, "first"), msg(Role::User, "second")];
    for message in &corrections {
        log.append_message(message.clone());
    }
    store.append(id, log.events()).await.unwrap();
    let mut cfg = config(&store, id);
    cfg.model.spec.context_window_size = Some(4096);
    cfg.runtime.compaction = Some(CompactionConfig {
        threshold: 0.001,
        recent_messages: 1,
    });
    let model = ScriptedModel::new(vec![]);
    let (run, rx) = AgentRun::resume(cfg.clone(), model.clone(), ToolRegistry::new())
        .await
        .unwrap();
    drain(run, rx).await;
    let calls = model.seen();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        &calls[0][..3],
        &[
            system.clone(),
            msg(Role::System, "independent"),
            msg(Role::System, "scope B")
        ]
    );
    assert_eq!(calls[0], log.projection().model_messages());
    let summary = json!(calls[1]).to_string();
    for protected in ["scope A", "scope B", "independent", "first", "second"] {
        assert!(!summary.contains(protected), "{summary}");
    }
    let mut log = SessionLog::from_events(stored(&store, id).await).unwrap();
    assert!(log.messages().windows(2).any(|w| w == corrections));
    assert!(log
        .projection()
        .model_messages()
        .contains(&msg(Role::System, "scope B")));
    for _ in 0..2 {
        log.append(change("scope", None));
    }
    store.append(id, log.unpersisted()).await.unwrap();
    let next = ScriptedModel::new(vec![]);
    let (run, rx) = AgentRun::resume(cfg, next.clone(), ToolRegistry::new())
        .await
        .unwrap();
    drain(run, rx).await;
    assert_eq!(next.seen()[0], log.projection().model_messages());
    let mut log = SessionLog::from_events(stored(&store, id).await).unwrap();
    let active = log.projection().model_messages();
    assert!(active.contains(&msg(Role::System, "independent")));
    assert!(!json!(active).to_string().contains("scope"));
    let target = msg(Role::System, "target");
    log.append(SessionEventKind::Handoff {
        from_agent: "source".into(),
        to_agent: "target".into(),
        messages: vec![target.clone()],
        budget_used: Default::default(),
    });
    let serialized = serde_json::to_vec(log.events()).unwrap();
    let replay = SessionLog::from_events(serde_json::from_slice(&serialized).unwrap()).unwrap();
    assert_eq!(log.projection(), replay.projection());
    assert_eq!(replay.projection().model_messages(), [target]);
}

#[tokio::test]
async fn check_condition_before_accepting_new_input() {
    use crate::session::inspection::inspect_session;
    let db = Arc::new(InMemorySessionStore::new());
    let mut cfg = config(&db, "s");
    let model = ScriptedModel::new(vec![]);
    let (h, rx) = AgentRun::start(
        cfg.clone(),
        "first".into(),
        model.clone(),
        ToolRegistry::new(),
    );
    drain(h, rx).await;
    cfg.resume_condition = inspect_session(db.as_ref(), "s").await.unwrap().observation;
    assert!(cfg.resume_condition.is_some());
    let lock = db.acquire_writer("s").await.unwrap();
    assert!(matches!(
        AgentRun::resume(cfg.clone(), model.clone(), ToolRegistry::new()).await,
        Err(SessionError::WriterConflict(_))
    ));
    drop(lock);
    let (h, rx) = AgentRun::resume(cfg.clone(), model.clone(), ToolRegistry::new())
        .await
        .unwrap();
    drain(h, rx).await;
    let saved = stored(&db, "s").await;
    assert!(matches!(
        AgentRun::resume_with_input(
            cfg.clone(),
            "stale".into(),
            model.clone(),
            ToolRegistry::new()
        )
        .await,
        Err(SessionError::StaleObservation)
    ));
    assert_eq!(stored(&db, "s").await, saved);
    cfg.resume_condition = inspect_session(db.as_ref(), "s").await.unwrap().observation;
    db.delete("s").await.unwrap();
    db.put_meta(&SessionMeta::new("s", "agent")).await.unwrap();
    db.append("s", &saved).await.unwrap();
    assert!(matches!(
        AgentRun::resume(cfg, model.clone(), ToolRegistry::new()).await,
        Err(SessionError::StaleObservation)
    ));
    assert_eq!(stored(&db, "s").await, saved);
    assert_eq!(model.seen().len(), 2);
}
