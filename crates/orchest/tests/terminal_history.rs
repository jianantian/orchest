//! Public session contract: successful terminal responses survive persistence.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use orchest::hook::{Hook, HookAction, ModelHookContext};
use orchest::model::{
    ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
    RequestOptions, Role, StopReason, StreamEvent, TokenUsage,
};
use orchest::run::{AgentConfig, AgentRun};
use orchest::session::{InMemorySessionStore, SessionLog, SessionStore};
use orchest::tool::{
    registry::ToolRegistry, Approval, JsonSchema, Tool, ToolContext, ToolDef, ToolError,
    ToolMetadata, ToolOutput,
};
use serde_json::{json, Value};
use tokio::sync::mpsc;

struct FakeModelAdapter {
    stop: StopReason,
    tool_turn: bool,
    calls: AtomicUsize,
}

#[async_trait]
impl ModelAdapter for FakeModelAdapter {
    fn provider_name(&self) -> &str {
        "fake"
    }
    fn model_name(&self) -> &str {
        "terminal-history"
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
        let first = self.calls.fetch_add(1, Ordering::SeqCst) == 0;
        let (content, stop_reason) = if first && self.tool_turn {
            (
                vec![ContentBlock::ToolUse {
                    id: "call-1".into(),
                    name: "echo".into(),
                    input: json!({}),
                }],
                StopReason::ToolUse,
            )
        } else {
            (
                vec![ContentBlock::Text("original".into())],
                self.stop.clone(),
            )
        };
        Ok(ModelResponse {
            content,
            stop_reason,
            usage: TokenUsage {
                input_tokens: 2,
                output_tokens: 1,
                ..Default::default()
            },
            option_adjustments: vec![],
        })
    }
}

struct Rewrite;
#[async_trait]
impl Hook for Rewrite {
    async fn after_model(&self, ctx: &mut ModelHookContext) -> HookAction {
        ctx.response = Some(vec![ContentBlock::Text("rewritten".into())]);
        HookAction::Continue
    }
}

#[tokio::test]
async fn terminal_log_keeps_accepted_assistant_content_once() {
    for stop in [StopReason::EndTurn, StopReason::MaxTokens] {
        for rewrite in [false, true] {
            let store = Arc::new(InMemorySessionStore::new());
            let mut config = AgentConfig::builder("terminal-history", "fake/terminal-history")
                .session_store(store.clone(), "history")
                .build()
                .unwrap();
            if rewrite {
                config = config.with_hook(Arc::new(Rewrite));
            }
            let adapter = Arc::new(FakeModelAdapter {
                stop: stop.clone(),
                tool_turn: false,
                calls: AtomicUsize::new(0),
            });
            let (handle, mut events) =
                AgentRun::start(config, "question".into(), adapter, ToolRegistry::new());
            let mut terminal = None;
            while let Some(event) = events.recv().await {
                if let orchest::events::RuntimeEvent::RunCompleted {
                    output,
                    stop_reason,
                } = event
                {
                    terminal = Some((output, stop_reason));
                }
            }
            handle.wait().await;
            let expected = if rewrite { "rewritten" } else { "original" };
            assert_eq!(terminal, Some((json!(expected), stop.clone())));
            let log = SessionLog::from_events(store.read("history", 1).await.unwrap()).unwrap();
            let assistants: Vec<_> = log
                .projection()
                .messages
                .iter()
                .filter(|m| m.role == Role::Assistant)
                .collect();
            assert_eq!(assistants.len(), 1, "stop={stop:?}, rewrite={rewrite}");
            assert_eq!(
                assistants[0].content,
                vec![ContentBlock::Text(expected.into())]
            );
        }
    }
}

struct Echo {
    metadata: ToolMetadata,
}
#[async_trait]
impl Tool for Echo {
    fn name(&self) -> &str {
        "echo"
    }
    fn description(&self) -> &str {
        "Echo"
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
    async fn execute(&self, _: Value, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::Immediate(json!({"ok":true})))
    }
}

#[tokio::test]
async fn tool_turn_and_terminal_turn_are_each_persisted_once() {
    let store = Arc::new(InMemorySessionStore::new());
    let config = AgentConfig::builder("tool-history", "fake/terminal-history")
        .session_store(store.clone(), "history")
        .build()
        .unwrap();
    let mut tools = ToolRegistry::new();
    tools
        .register(Arc::new(Echo {
            metadata: ToolMetadata {
                approval: Approval::Never,
                ..Default::default()
            },
        }))
        .unwrap();
    let adapter = Arc::new(FakeModelAdapter {
        stop: StopReason::EndTurn,
        tool_turn: true,
        calls: AtomicUsize::new(0),
    });
    let (handle, mut events) = AgentRun::start(config, "question".into(), adapter, tools);
    while events.recv().await.is_some() {}
    handle.wait().await;
    let log = SessionLog::from_events(store.read("history", 1).await.unwrap()).unwrap();
    let assistants: Vec<_> = log
        .projection()
        .messages
        .iter()
        .filter(|m| m.role == Role::Assistant)
        .collect();
    assert_eq!(assistants.len(), 2);
    assert!(
        matches!(&assistants[0].content[..], [ContentBlock::ToolUse { id, .. }] if id == "call-1")
    );
    assert_eq!(
        assistants[1].content,
        vec![ContentBlock::Text("original".into())]
    );
}
