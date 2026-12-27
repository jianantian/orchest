//! Exercise the same public entry point for a task, a conversation and a decision.
//! This file can also be copied to a standalone crates.io consumer.
use async_trait::async_trait;
use orchest::{
    events::{MessageDelta, RunFailureKind, RuntimeEvent},
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, StopReason, StreamEvent,
    },
    run::{AgentConfig, AgentRun, RunOutcome},
    tool::{
        in_process::InProcessTool, registry::ToolRegistry, Approval, ToolDef, ToolMetadata,
        ToolOutput,
    },
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tokio::sync::mpsc;

#[derive(Clone, Copy)]
enum Scenario {
    Task,
    Conversation,
    Interrupted,
    Truncated,
    Decision,
    Duplicate,
}
struct FakeModel {
    scenario: Scenario,
    calls: AtomicUsize,
}

#[async_trait]
impl ModelAdapter for FakeModel {
    fn provider_name(&self) -> &str {
        "fixture"
    }
    fn model_name(&self) -> &str {
        "fixture"
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    async fn complete(
        &self,
        messages: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        stream: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let first = self.calls.fetch_add(1, Ordering::Relaxed) == 0;
        let call = |id: &str| ContentBlock::ToolUse {
            id: id.into(),
            name: "lookup".into(),
            input: json!({"key":"a"}),
        };
        let (content, stop_reason) = match (first, self.scenario) {
            (true, Scenario::Task) => {
                (vec![ContentBlock::Text("done".into())], StopReason::EndTurn)
            }
            (true, Scenario::Duplicate) => (vec![call("1"), call("2")], StopReason::ToolUse),
            (true, _) => (vec![call("1")], StopReason::ToolUse),
            (false, scenario) => {
                assert!(messages.iter().flat_map(|m|&m.content).any(|b|matches!(b,
                    ContentBlock::ToolResult{tool_use_id,content} if tool_use_id=="1" && content["source"]=="a")));
                stream
                    .unwrap()
                    .send(StreamEvent::Text {
                        delta: "draft".into(),
                    })
                    .await
                    .unwrap();
                if matches!(scenario, Scenario::Interrupted) {
                    return Err(ModelError::internal("fixture", "interrupted"));
                }
                let stop = if matches!(scenario, Scenario::Truncated) {
                    StopReason::MaxTokens
                } else {
                    StopReason::EndTurn
                };
                (vec![ContentBlock::Text("draft finished".into())], stop)
            }
        };
        Ok(ModelResponse {
            content,
            stop_reason,
            usage: Default::default(),
            option_adjustments: vec![],
        })
    }
}

struct Trace {
    root: RunOutcome,
    receipts: Vec<Value>,
    preview: String,
    calls: usize,
    executions: usize,
}

impl Trace {
    fn accepted_text(&self) -> Option<&str> {
        match &self.root {
            RunOutcome::Completed {
                output,
                stop_reason: StopReason::EndTurn,
            } => output.as_str().filter(|s| !s.trim().is_empty()),
            _ => None,
        }
    }
}
async fn run(scenario: Scenario, steps: u32) -> Trace {
    let mut cfg = AgentConfig::builder("host", "fixture")
        .max_steps(steps)
        .build()
        .unwrap();
    cfg.runtime.event_channel_capacity = 1;
    cfg.retry_policy = None;
    if matches!(scenario, Scenario::Duplicate | Scenario::Decision) && steps == 1 {
        cfg.model.options.generation = Some(Box::new(orchest_protocol::GenerationOptions {
            tool_choice: Some(orchest_protocol::ToolChoice::Named("lookup".into())),
            parallel_tool_calls: Some(false),
            ..Default::default()
        }));
    }
    let executions = Arc::new(AtomicUsize::new(0));
    let counter = executions.clone();
    let mut registry = ToolRegistry::new();
    registry
        .register(Arc::new(InProcessTool::new(
            "lookup".into(),
            "Return one source".into(),
            json!({"type":"object","required":["key"],"properties":{"key":{"type":"string"}}}),
            None,
            ToolMetadata {
                approval: Approval::Never,
                ..Default::default()
            },
            Arc::new(move |input, _| {
                counter.fetch_add(1, Ordering::Relaxed);
                Box::pin(async move { Ok(ToolOutput::Immediate(json!({"source":input["key"]}))) })
            }),
        )))
        .unwrap();
    let model = Arc::new(FakeModel {
        scenario,
        calls: AtomicUsize::new(0),
    });
    let (handle, mut stream) =
        AgentRun::start_with_messages(cfg, vec![], "go".into(), model.clone(), registry);
    let mut receipts = vec![];
    let mut preview = String::new();
    while let Some(event) = stream.recv().await {
        match event {
            RuntimeEvent::ToolCallCompleted { output, .. } => receipts.push(output),
            RuntimeEvent::MessageUpdated {
                delta: MessageDelta::Text { text },
                ..
            } => preview.push_str(&text),
            _ => {}
        }
    }
    Trace {
        root: handle.outcome().unwrap(),
        receipts,
        preview,
        calls: model.calls.load(Ordering::Relaxed),
        executions: executions.load(Ordering::Relaxed),
    }
}

#[tokio::test]
async fn ordinary_task_accepts_root_text_without_a_tool() {
    let t = run(Scenario::Task, 1).await;
    assert_eq!(t.accepted_text(), Some("done"));
    assert_eq!((t.calls, t.executions), (1, 0));
}
#[tokio::test]
async fn conversation_uses_receipt_for_citation_and_root_for_reply() {
    let t = run(Scenario::Conversation, 2).await;
    assert_eq!(t.preview, "draft");
    assert_eq!(t.receipts, [json!({"source":"a"})]);
    assert_eq!(t.accepted_text(), Some("draft finished"));
    assert_eq!((t.calls, t.executions), (2, 1));
}
#[tokio::test]
async fn a_preview_and_a_receipt_do_not_confirm_a_reply() {
    for scenario in [Scenario::Interrupted, Scenario::Truncated] {
        let t = run(scenario, 2).await;
        assert_eq!(t.preview, "draft");
        assert_eq!((t.receipts.len(), t.executions, t.calls), (1, 1, 2));
        assert_eq!(t.accepted_text(), None);
        match scenario {
            Scenario::Interrupted => assert!(matches!(t.root, RunOutcome::Failed { .. })),
            _ => assert!(matches!(
                t.root,
                RunOutcome::Completed {
                    stop_reason: StopReason::MaxTokens,
                    ..
                }
            )),
        }
    }
}
#[tokio::test]
async fn named_tool_choice_constrains_dispatch_but_does_not_end_the_loop() {
    let t = run(Scenario::Decision, 1).await;
    assert_eq!((t.calls, t.executions, t.receipts.len()), (1, 1, 1));
    assert!(matches!(
        t.root,
        RunOutcome::Failed {
            kind: RunFailureKind::MaxStepsReached,
            ..
        }
    ));
    let follow = run(Scenario::Decision, 2).await;
    assert_eq!((follow.calls, follow.executions), (2, 1));
    assert_eq!(follow.accepted_text(), Some("draft finished"));
    let bad = run(Scenario::Duplicate, 1).await;
    assert_eq!((bad.calls, bad.executions, bad.receipts.len()), (1, 0, 0));
    assert!(matches!(bad.root, RunOutcome::Failed { .. }));
}
