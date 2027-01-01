//! Check the actual delegated model request, not only a hand-built ToolContext.
use async_trait::async_trait;
use orchest::model::{
    ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
    RequestOptions, Role, StopReason, StreamEvent, TokenUsage,
};
use orchest::run::{AgentConfig, AgentRun};
use orchest::tool::{registry::ToolRegistry, ContextMode, ToolDef};
use serde_json::json;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Default)]
struct FakeAdapter {
    parent: bool,
    calls: Mutex<Vec<Vec<Message>>>,
}

#[async_trait]
impl ModelAdapter for FakeAdapter {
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
        let mut calls = self.calls.lock().unwrap();
        calls.push(messages.to_vec());
        let (item, stop_reason) = if self.parent && calls.len() == 1 {
            (
                ContentBlock::ToolUse {
                    id: "delegate-1".into(),
                    name: "spawn_child".into(),
                    input: json!({"input":"CHILD_REQUEST"}),
                },
                StopReason::ToolUse,
            )
        } else {
            (ContentBlock::Text("done".into()), StopReason::EndTurn)
        };
        Ok(ModelResponse {
            content: if stop_reason == StopReason::ToolUse {
                vec![ContentBlock::Text("parent private reasoning".into()), item]
            } else {
                vec![item]
            },
            usage: TokenUsage::default(),
            stop_reason,
            option_adjustments: vec![],
        })
    }
}

fn config(name: &str) -> AgentConfig {
    let mut cfg = AgentConfig::builder(name, "mock/mock")
        .max_steps(4)
        .build()
        .unwrap();
    cfg.system_prompt = format!("{name}_SYSTEM");
    cfg
}

async fn probe(depth: usize, grant: Option<bool>) {
    let mode = match NonZeroUsize::new(depth) {
        Some(depth) => ContextMode::Fork { depth },
        None => ContextMode::Fresh,
    };
    let parent = Arc::new(FakeAdapter {
        parent: true,
        ..Default::default()
    });
    let child = Arc::new(FakeAdapter::default());
    let mut registry = ToolRegistry::new();
    registry
        .register(
            config("CHILD")
                .as_tool("spawn_child", "delegate")
                .model(child.clone())
                .registry(ToolRegistry::new())
                .context_mode(mode)
                .build()
                .unwrap(),
        )
        .unwrap();
    let mut cfg = config("PARENT");
    if let Some(allow) = grant {
        cfg.execution_description.authorization_domain = Some("test".into());
        cfg.execution_description.policy_revision = Some("1".into());
        let mut policy = orchest::run::context::ContextConfig::authorized();
        policy.allow_fork = allow;
        cfg.context = Some(policy);
    }
    let (handle, mut rx) = AgentRun::start(cfg, "PARENT_REQUEST".into(), parent.clone(), registry);
    while rx.recv().await.is_some() {}
    handle.wait().await;
    let parent_calls = parent.calls.lock().unwrap();
    if depth > 0 && grant == Some(false) {
        assert_eq!(parent_calls.len(), 1);
        assert!(child.calls.lock().unwrap().is_empty());
        return;
    }
    assert_eq!(parent_calls.len(), 2);
    assert!(parent_calls[1].iter().flat_map(|m| &m.content).any(
        |b| matches!(b,ContentBlock::ToolResult {tool_use_id,..} if tool_use_id=="delegate-1")
    ));
    let child_calls = child.calls.lock().unwrap();
    assert_eq!(child_calls.len(), 1);
    let messages = &child_calls[0];

    let blocks = || messages.iter().flat_map(|m| &m.content);
    assert_eq!(
        blocks()
            .filter(|b| matches!(b,ContentBlock::ToolUse{id,..} if id=="delegate-1"))
            .count(),
        0
    );
    assert!(!blocks().any(|b| matches!(b, ContentBlock::ToolResult { .. })));
    assert_eq!(
        blocks().any(|b| matches!(b,ContentBlock::Text(s) if s=="PARENT_REQUEST")),
        depth > 0
    );
    assert!(!blocks().any(|b| matches!(b,ContentBlock::Text(s) if s=="PARENT_SYSTEM")));
    assert_eq!(messages.len(), 2 + usize::from(depth > 0));
    assert_eq!(messages.last().unwrap().role, Role::User);
    assert_eq!(
        messages.last().unwrap().content,
        vec![ContentBlock::Text("CHILD_REQUEST".into())]
    );
}

#[tokio::test]
async fn delegation_excludes_open_call_and_parent_authority() {
    for depth in [0, 1, 2, 3] {
        tokio::time::timeout(Duration::from_secs(10), probe(depth, None))
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn delegation_requires_a_separate_history_grant() {
    probe(2, Some(false)).await;
    probe(2, Some(true)).await;
    probe(0, Some(false)).await;
}
