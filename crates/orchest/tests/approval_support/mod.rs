use async_trait::async_trait;
use orchest::{
    hook::{Hook, HookAction, ToolHookContext},
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, StopReason, StreamEvent, TokenUsage,
    },
    run::{AgentConfig, AgentRun},
    session::{approval::*, inspection::ExecutionDescription, SessionStore},
    tool::{
        registry::ToolRegistry, Approval, Tool, ToolContext, ToolDef, ToolError, ToolMetadata,
        ToolOutput,
    },
};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        Arc, Mutex,
    },
};
use tokio::sync::mpsc;
pub fn clock() -> Option<u64> {
    Some(10)
}
#[derive(Default)]
pub struct FakeHost {
    pub hook: AtomicUsize,
    pub calls: Mutex<Vec<Value>>,
    pub messages: Mutex<Vec<Vec<Message>>>,
    pub multiple: bool,
    pub complete: bool,
    pub structured: bool,
    pub summary: Option<&'static str>,
    pub summaries: Mutex<Vec<Vec<Message>>>,
    pub real_clock: bool,
    pub journal: Option<std::path::PathBuf>,
}
#[async_trait]
impl Hook for FakeHost {
    async fn before_tool(&self, ctx: &mut ToolHookContext) -> HookAction {
        self.hook.fetch_add(1, SeqCst);
        ctx.tool_input = json!({"value":"effective-secret"});
        HookAction::Continue
    }
}
mod model;
mod tool;
use self::tool::FakeTool;
impl FakeHost {
    pub fn registry(self: &Arc<Self>) -> ToolRegistry {
        let mut r = ToolRegistry::new();
        r.register(Arc::new(FakeTool(
            self.clone(),
            ToolMetadata {
                approval: Approval::Always,
                ..Default::default()
            },
        )))
        .unwrap();
        r
    }
    pub fn config(self: &Arc<Self>, db: Arc<dyn SessionStore>, dir: &Path) -> AgentConfig {
        let mut cfg = AgentConfig::builder("agent", "mock/mock")
            .max_steps(6)
            .session_store(db, "s")
            .build()
            .unwrap()
            .with_hook(self.clone());
        if self.structured {
            cfg.runtime.result_schema = Some(json!({"type":"object","required":["ack"]}));
        }
        cfg.execution_description = ExecutionDescription {
            authorization_domain: Some("org".into()),
            policy_revision: Some("p".into()),
            tools: Some([("send".into(), Some("v1".into()))].into()),
            ..Default::default()
        };
        cfg.durable_approval = Some(Options {
            directory: dir.into(),
            ttl_ms: if self.real_clock { 600000 } else { 90 },
            clock: if self.real_clock { system_clock } else { clock },
        });
        cfg
    }
    pub async fn start(self: &Arc<Self>, db: Arc<dyn SessionStore>, dir: &Path) -> Key {
        let (h, mut events) = AgentRun::start(
            self.config(db.clone(), dir),
            "hello".into(),
            self.clone(),
            self.registry(),
        );
        let mut key = None;
        while let Some(e) = events.recv().await {
            match e {
                orchest::events::RuntimeEvent::RequestOpened { request } => {
                    let r = inspect(&*db, "s", clock).await.unwrap();
                    assert_eq!(r.approvals[0].stage, Stage::Waiting);
                    assert_eq!(request.id, r.approvals[0].key.request);
                    assert!(!request.payload.to_string().contains("secret"));
                    key = Some(r.approvals[0].key.clone());
                }
                orchest::events::RuntimeEvent::RunFailed { error, .. } => panic!("{error}"),
                _ => (),
            }
        }
        assert!(matches!(
            h.outcome(),
            Ok(orchest::run::RunOutcome::WaitingForApproval { .. })
        ));
        h.wait().await;
        key.unwrap()
    }
}
