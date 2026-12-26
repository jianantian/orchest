use super::*;
use crate::{
    events::RuntimeEvent,
    hook::{Hook, ModelHookAction, ModelHookContext},
    run::{
        context::{ContextConfig, ContextRead, ContextSource, ContextUpdate, CurrentValue},
        CompactionConfig,
    },
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};

#[derive(Default)]
struct Adapter {
    seen: Mutex<Vec<Vec<Message>>>,
    summaries: AtomicUsize,
    finish: bool,
}

#[async_trait::async_trait]
impl ModelAdapter for Adapter {
    fn provider_name(&self) -> &str {
        "fixture"
    }
    fn model_name(&self) -> &str {
        "fixture"
    }
    fn capabilities(&self) -> ModelCapabilities {
        Default::default()
    }
    async fn complete(
        &self,
        m: &[Message],
        t: &[ToolDef],
        o: &RequestOptions,
        tx: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        if tx.is_none() {
            self.summaries.fetch_add(1, Ordering::SeqCst);
        } else {
            self.seen.lock().unwrap().push(m.to_vec());
        }
        if self.finish && tx.is_some() {
            return Ok(ModelResponse {
                content: vec![ContentBlock::Text("done".into())],
                stop_reason: StopReason::EndTurn,
                usage: TokenUsage::default(),
                option_adjustments: vec![],
            });
        }
        FakeReader.complete(m, t, o, tx).await
    }
}
fn config(db: Arc<InMemorySessionStore>) -> AgentConfig {
    let mut cfg = AgentConfig::builder("agent", "fixture")
        .session_store(db, "s")
        .max_steps(25)
        .enable_compaction(CompactionConfig {
            threshold: 0.8,
            recent_messages: 12,
        })
        .build()
        .unwrap();
    cfg.model.spec.context_window_size = Some(6000);
    cfg.model.options.max_tokens = Some(256);
    cfg.execution_description = description();
    let entry = read(resource("A", "v1"));
    let mut context = ContextConfig::authorized();
    context.facts.reads.push(ContextRead {
        tool: entry.tool,
        input: entry.input,
        resource: entry.resource,
        text_sha256: digest(&" record".repeat(768)),
    });
    cfg.context = Some(context);
    cfg
}
async fn drain(
    (h, mut rx): (crate::run::RunHandle, crate::run::EventReceiver),
) -> Result<(), String> {
    let mut outcome = Err("missing terminal event".into());
    while let Some(e) = rx.recv().await {
        match e {
            RuntimeEvent::RunCompleted { .. } => outcome = Ok(()),
            RuntimeEvent::RunFailed { error, .. } => outcome = Err(error),
            _ => {}
        }
    }
    h.wait().await;
    outcome
}
fn counts(messages: &[Message]) -> (usize, usize) {
    let mut full = 0;
    let mut receipt = 0;
    for block in messages.iter().flat_map(|m| &m.content) {
        if let ContentBlock::ToolResult { content, .. } = block {
            if content.get("text").is_some() {
                full += 1;
            }
            if content["same_as_tool_use_id"] == "call-0" {
                receipt += 1;
            }
        }
    }
    (full, receipt)
}

#[tokio::test]
async fn managed_attempts_rebuild_on_resume_and_do_not_modify_history() {
    let db = Arc::new(InMemorySessionStore::new());
    let adapter = Arc::new(Adapter::default());
    drain(AgentRun::start(
        config(db.clone()),
        "read".into(),
        adapter.clone(),
        registry(),
    ))
    .await
    .unwrap();
    assert_eq!(counts(adapter.seen.lock().unwrap().last().unwrap()), (1, 9));
    let before = db.read("s", 1).await.unwrap();
    assert_eq!(
        counts(SessionLog::from_events(before.clone()).unwrap().messages()),
        (10, 0)
    );
    let cfg = config(db.clone());
    drain(
        AgentRun::resume_with_input(cfg, "compare".into(), adapter.clone(), registry())
            .await
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(counts(adapter.seen.lock().unwrap().last().unwrap()), (1, 9));
    assert_eq!(adapter.summaries.load(Ordering::SeqCst), 0);
    assert!(db.read("s", 1).await.unwrap().starts_with(&before));
    let n = adapter.seen.lock().unwrap().len();
    for drop_policy in [true, false] {
        let mut cfg = config(db.clone());
        if drop_policy {
            cfg.context = None;
        } else {
            cfg.execution_description.authorization_domain = Some("other".into());
        }
        let run = AgentRun::resume_with_input(cfg, "new".into(), adapter.clone(), registry()).await;
        if let Ok(pair) = run {
            assert!(drain(pair).await.is_err());
        }
        assert_eq!(adapter.seen.lock().unwrap().len(), n);
    }
}

struct RemoveAnchor(AtomicUsize);
#[async_trait::async_trait]
impl Hook for RemoveAnchor {
    async fn before_model(&self, ctx: &mut ModelHookContext) -> ModelHookAction {
        self.0.fetch_add(1, Ordering::SeqCst);
        if counts(&ctx.messages).1 > 0 {
            ctx.messages
                .retain(|m| counts(std::slice::from_ref(m)).0 == 0);
        }
        ModelHookAction::Continue
    }
}
#[tokio::test]
async fn dangling_receipt_stops_before_adapter_and_summary() {
    let hook = Arc::new(RemoveAnchor(AtomicUsize::new(0)));
    let cfg = config(Arc::new(InMemorySessionStore::new())).with_hook(hook.clone());
    let adapter = Arc::new(Adapter::default());
    let e = drain(AgentRun::start(
        cfg,
        "read".into(),
        adapter.clone(),
        registry(),
    ))
    .await
    .unwrap_err();
    assert!(e.contains("context changed"), "{e}");
    assert_eq!(hook.0.load(Ordering::SeqCst), 3);
    assert_eq!(adapter.seen.lock().unwrap().len(), 2);
    assert_eq!(adapter.summaries.load(Ordering::SeqCst), 0);
}

struct Revoke(ContextConfig);
#[async_trait::async_trait]
impl Hook for Revoke {
    async fn before_model(&self, _: &mut ModelHookContext) -> ModelHookAction {
        self.0.revoke();
        ModelHookAction::Continue
    }
}
#[tokio::test]
async fn revocation_inside_hook_prevents_all_dispatch() {
    let cfg = config(Arc::new(InMemorySessionStore::new()));
    let hook = Revoke(cfg.context.clone().unwrap());
    let adapter = Arc::new(Adapter::default());
    assert!(drain(AgentRun::start(
        cfg.with_hook(Arc::new(hook)),
        "read".into(),
        adapter.clone(),
        registry()
    ))
    .await
    .is_err());
    assert!(adapter.seen.lock().unwrap().is_empty());
    assert_eq!(adapter.summaries.load(Ordering::SeqCst), 0);
}

struct Source(AtomicUsize);
#[async_trait::async_trait]
impl ContextSource for Source {
    async fn snapshot(&self, r: &[Resource]) -> Option<ContextUpdate> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Some(ContextUpdate {
            current: r.to_vec(),
            values: vec![CurrentValue {
                resource: r[0].clone(),
                text: "current-value".into(),
            }],
            ..Default::default()
        })
    }
}
#[tokio::test]
async fn authorized_state_is_ephemeral_and_required_state_never_guessed() {
    let source = Arc::new(Source(AtomicUsize::new(0)));
    for allow in [true, false] {
        let db = Arc::new(InMemorySessionStore::new());
        let mut cfg = config(db.clone());
        let policy = cfg.context.as_mut().unwrap();
        policy.require_current.push(resource("B", "latest"));
        if allow {
            policy.source = Some(source.clone());
        }
        let adapter = Arc::new(Adapter::default());
        let result = drain(AgentRun::start(
            cfg,
            "read".into(),
            adapter.clone(),
            registry(),
        ))
        .await;
        assert_eq!(result.is_ok(), allow, "{result:?}");
        {
            let seen = adapter.seen.lock().unwrap();
            assert_eq!(seen.len(), if allow { 11 } else { 0 });
            assert_eq!(source.0.load(Ordering::SeqCst), 11);
            for m in seen.iter() {
                assert_eq!(
                    serde_json::to_string(m)
                        .unwrap()
                        .matches("current-value")
                        .count(),
                    1
                );
            }
        }
        assert!(!serde_json::to_string(&db.read("s", 1).await.unwrap())
            .unwrap()
            .contains("current-value"));
    }
}

#[tokio::test]
async fn same_overflowing_log_only_needs_summary_without_a_verified_read() {
    let original = Arc::new(InMemorySessionStore::new());
    let mut seed = config(original.clone());
    seed.context = None;
    seed.model.spec.context_window_size = None;
    seed.runtime.compaction = None;
    drain(AgentRun::start(
        seed,
        "read".into(),
        Arc::new(FakeReader),
        registry(),
    ))
    .await
    .unwrap();
    let prefix = original.read("s", 1).await.unwrap();
    let meta = original.get_meta("s").await.unwrap().unwrap();
    for mode in ["legacy", "managed", "fallback", "pinned"] {
        let db = Arc::new(InMemorySessionStore::new());
        db.put_meta(&meta).await.unwrap();
        db.append("s", &prefix).await.unwrap();
        let mut cfg = config(db.clone());
        match mode {
            "legacy" => cfg.context = None,
            "managed" => (),
            _ => {
                let policy = cfg.context.as_mut().unwrap();
                policy.allow_summary = true;
                policy.facts.reads.clear();
                if mode == "pinned" {
                    policy.required.push(resource("A", "v1"));
                }
            }
        }
        let adapter = Arc::new(Adapter {
            finish: true,
            ..Default::default()
        });
        let pair =
            AgentRun::resume_with_input(cfg, "compare only".into(), adapter.clone(), registry())
                .await
                .unwrap();
        let result = drain(pair).await;
        assert!(db.read("s", 1).await.unwrap().starts_with(&prefix));
        let seen = adapter.seen.lock().unwrap();
        let summaries = adapter.summaries.load(Ordering::SeqCst);
        if mode == "pinned" {
            assert!(result.unwrap_err().contains("required context unavailable"));
            assert!(seen.is_empty());
            assert_eq!(summaries, 0);
            continue;
        }
        result.unwrap();
        assert_eq!(seen.len(), 1, "{mode}");
        assert!(serde_json::to_string(&seen[0])
            .unwrap()
            .contains("compare only"));
        if mode == "managed" {
            assert_eq!(counts(&seen[0]), (1, 9));
            assert_eq!(summaries, 0);
        } else {
            assert_eq!(summaries, 1, "{mode}");
        }
    }
}
