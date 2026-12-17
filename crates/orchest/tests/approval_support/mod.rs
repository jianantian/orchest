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
}
#[async_trait]
impl Hook for FakeHost {
    async fn before_tool(&self, ctx: &mut ToolHookContext) -> HookAction {
        self.hook.fetch_add(1, SeqCst);
        ctx.tool_input = json!({"value":"effective-secret"});
        HookAction::Continue
    }
}
#[async_trait]
impl ModelAdapter for FakeHost {
    fn provider_name(&self) -> &str {
        "mock"
    }
    fn model_name(&self) -> &str {
        "mock"
    }
    fn capabilities(&self) -> ModelCapabilities {
        Default::default()
    }
    async fn complete(
        &self,
        messages: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        self.messages.lock().unwrap().push(messages.to_vec());
        let done = messages
            .iter()
            .flat_map(|m| &m.content)
            .any(|b| matches!(b, ContentBlock::ToolResult { .. }));
        let ids = if self.multiple {
            vec!["b", "d"]
        } else {
            vec!["b"]
        };
        Ok(ModelResponse {
            usage: TokenUsage::default(),
            option_adjustments: vec![],
            stop_reason: if done {
                StopReason::EndTurn
            } else {
                StopReason::ToolUse
            },
            content: if done {
                vec![ContentBlock::Text("done".into())]
            } else {
                ids.into_iter()
                    .map(|id| ContentBlock::ToolUse {
                        id: id.into(),
                        name: "send".into(),
                        input: json!({"value":"original"}),
                    })
                    .collect()
            },
        })
    }
}
pub struct FakeTool(pub Arc<FakeHost>, pub ToolMetadata);
#[async_trait]
impl Tool for FakeTool {
    fn name(&self) -> &str {
        "send"
    }
    fn description(&self) -> &str {
        "fixture"
    }
    fn input_schema(&self) -> &Value {
        &Value::Null
    }
    fn output_schema(&self) -> Option<&Value> {
        None
    }
    fn metadata(&self) -> &ToolMetadata {
        &self.1
    }
    async fn execute(&self, input: Value, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        self.0.calls.lock().unwrap().push(input);
        Ok(ToolOutput::Immediate(json!("sent")))
    }
}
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
        cfg.execution_description = ExecutionDescription {
            authorization_domain: Some("org".into()),
            policy_revision: Some("p".into()),
            tools: Some([("send".into(), Some("v1".into()))].into()),
            ..Default::default()
        };
        cfg.durable_approval = Some(Options {
            directory: dir.into(),
            ttl_ms: 90,
            clock,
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
        h.wait().await;
        key.unwrap()
    }
}
