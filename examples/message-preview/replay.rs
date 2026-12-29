//! Cross-language fixture producer. Only preview.rs belongs in a consumer.
mod preview;

use async_trait::async_trait;
use orchest::{
    bindings::run_event_to_wire_value,
    events::{MessageDelta, RuntimeEvent as E},
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, StopReason, StreamEvent as S,
    },
    run::{
        AgentConfig, AgentRun, BackoffStrategy, Cancellation, RequestResponse, RetryPolicy, RunId,
        RunOutcome,
    },
    tool::{
        in_process::InProcessTool, registry::ToolRegistry, Approval, ToolDef, ToolMetadata,
        ToolOutput,
    },
};
use preview::{Change, Preview};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::{mpsc, watch};

#[derive(Default)]
struct Adapter(AtomicUsize);

#[async_trait]
impl ModelAdapter for Adapter {
    fn provider_name(&self) -> &str {
        "fixture"
    }
    fn model_name(&self) -> &str {
        "preview"
    }
    fn capabilities(&self) -> ModelCapabilities {
        Default::default()
    }
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        stream: Option<mpsc::Sender<S>>,
    ) -> Result<ModelResponse, ModelError> {
        let tx = stream.unwrap();
        let text = |s: &str| S::Text { delta: s.into() };
        let (block, stop_reason) = match self.0.fetch_add(1, Ordering::SeqCst) {
            0 => {
                tx.send(text("draft\nunfinished")).await.unwrap();
                return Err(ModelError::internal("cut", "stream_interrupted"));
            }
            1 => {
                tx.send(text("looking up\n")).await.unwrap();
                tx.send(S::ToolUseStart {
                    id: "call".into(),
                    name: "lookup".into(),
                })
                .await
                .unwrap();
                tx.send(S::ToolUseArgsChunk {
                    id: "call".into(),
                    delta: "{}".into(),
                })
                .await
                .unwrap();
                tx.send(S::ToolUseEnd { id: "call".into() }).await.unwrap();
                (
                    ContentBlock::ToolUse {
                        id: "call".into(),
                        name: "lookup".into(),
                        input: json!({}),
                    },
                    StopReason::ToolUse,
                )
            }
            2 => {
                tx.send(S::Thinking {
                    delta: "private".into(),
                })
                .await
                .unwrap();
                tx.send(text("答")).await.unwrap();
                tx.send(text("案\n")).await.unwrap();
                (ContentBlock::Text("答案\n".into()), StopReason::EndTurn)
            }
            _ => panic!("extra generation"),
        };
        Ok(ModelResponse {
            content: vec![block],
            stop_reason,
            usage: Default::default(),
            option_adjustments: vec![],
        })
    }
}

async fn drive(cancel: bool) -> Vec<E> {
    let mut config = AgentConfig::builder("preview", "fixture")
        .retry_policy(RetryPolicy {
            max_retries: 1,
            backoff: BackoffStrategy::Fixed(Duration::ZERO),
        })
        .build()
        .unwrap();
    config.runtime.event_channel_capacity = 1;
    let mut registry = ToolRegistry::new();
    let effects = Arc::new(AtomicUsize::new(0));
    let counter = effects.clone();
    registry
        .register(Arc::new(InProcessTool::new(
            "lookup".into(),
            "Lookup".into(),
            json!({"type":"object"}),
            None,
            ToolMetadata {
                approval: Approval::Always,
                ..Default::default()
            },
            Arc::new(move |_, _| {
                counter.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { Ok(ToolOutput::Immediate(json!({"source":"A"}))) })
            }),
        )))
        .unwrap();
    let adapter = Arc::new(Adapter::default());
    let (handle, mut events) = AgentRun::start(config, "query".into(), adapter.clone(), registry);
    // The renderer never polls. Keep only the latest complete snapshot for it.
    let (display, reader) = watch::channel(String::new());
    let mut preview = Preview::default();
    let mut buffer = String::new();
    let mut trace = Vec::new();
    let mut approvals = 0;
    while let Some(event) = events.recv().await {
        if let Some(change) = preview.observe(&event) {
            match change {
                Change::Start { .. } | Change::Discard => buffer.clear(),
                Change::Append { text } => buffer.push_str(text),
                Change::End => {}
            }
            display.send_replace(buffer.clone());
        }
        if let E::ApprovalRequested { request_id, .. } = &event {
            approvals += 1;
            assert!(buffer.is_empty());
            if cancel {
                handle.cancel(Cancellation::user());
            } else {
                // Only this synthetic lookup is pre-authorized by the test.
                handle
                    .respond(request_id, RequestResponse::approve())
                    .await
                    .unwrap();
            }
        }
        trace.push(event);
    }
    assert_eq!(approvals, 1);
    // A step may span multiple attempts. Neither count proves a billed request.
    let steps = trace
        .iter()
        .filter(|e| matches!(e, E::ModelCallStarted { .. }))
        .count();
    assert_eq!(steps, if cancel { 1 } else { 2 });
    assert_eq!(adapter.0.load(Ordering::SeqCst), steps + 1);
    assert!(reader.borrow().is_empty());
    assert_eq!(effects.load(Ordering::SeqCst), usize::from(!cancel));
    let root = handle.outcome().unwrap();
    if cancel {
        assert!(matches!(root, RunOutcome::Aborted { .. }));
    } else {
        assert!(
            matches!(root, RunOutcome::Completed{stop_reason:StopReason::EndTurn,output} if output=="答案\n")
        );
    }
    trace
}

fn row(events: &[E]) -> Value {
    let mut preview = Preview::default();
    let mut rows: Vec<_> = events
        .iter()
        .map(|event| {
            json!([
                run_event_to_wire_value(event).unwrap(),
                preview.observe(event)
            ])
        })
        .collect();
    rows.push(json!([null, preview.clear()]));
    Value::Array(rows)
}

#[tokio::test]
async fn primary_preview() {
    let (trace, cancel) = tokio::time::timeout(Duration::from_secs(10), async {
        (drive(false).await, drive(true).await)
    })
    .await
    .unwrap();
    let mut starts = vec![];
    let mut order = vec![];
    let mut raw = String::new();
    for event in &trace {
        match event {
            E::MessageStarted { message_id, .. } => {
                starts.push(message_id);
                order.push("start");
            }
            E::MessageEnded {
                message_id,
                stop_reason,
                ..
            } => {
                assert_eq!(starts.last(), Some(&message_id));
                order.push(match stop_reason {
                    None => "cut",
                    Some(StopReason::ToolUse) => "tool",
                    Some(StopReason::EndTurn) => "end",
                    _ => panic!(),
                });
            }
            E::ModelRetry { .. } => order.push("retry"),
            E::ModelStreamChunk {
                delta: S::Text { delta },
            } => raw.push_str(delta),
            _ => {}
        }
    }
    assert_eq!(
        starts
            .into_iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        3
    );
    assert_eq!(
        order,
        ["start", "cut", "retry", "start", "tool", "start", "end"]
    );
    assert_eq!(raw, "draft\nunfinishedlooking up\n答案\n");
    let success = row(&trace);
    let changes: Vec<_> = success
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|pair| pair[1]["type"].as_str())
        .collect();
    assert_eq!(
        changes,
        [
            "start", "append", "discard", "start", "append", "discard", "start", "append",
            "append", "end", "discard"
        ]
    );
    let visible: Vec<_> = success
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|pair| pair[1]["text"].as_str())
        .collect();
    assert_eq!(visible, ["draft\nunfinished", "looking up\n", "答", "案\n"]);
    let traces = json!({"success":success,"cancel":row(&cancel),"edges":edges()});
    if let Some(path) = std::env::var_os("ORCHEST_PREVIEW_TRACE") {
        std::fs::write(path, serde_json::to_vec(&traces).unwrap()).unwrap();
    }
}

fn edges() -> Value {
    let start = || E::MessageStarted {
        message_id: "root".into(),
        step: 0,
    };
    let update = |id: &str, delta| E::MessageUpdated {
        message_id: id.into(),
        delta,
    };
    let text = |id: &str| {
        update(
            id,
            MessageDelta::Text {
                text: "partial".into(),
            },
        )
    };
    let end = |stop_reason| E::MessageEnded {
        message_id: "root".into(),
        content: vec![],
        stop_reason,
    };
    let events = vec![
        start(),
        text("old"),
        E::ChildRunEvent {
            child_run_id: RunId::new(),
            run_depth: 1,
            event: Box::new(text("root")),
        },
        E::SubAgentEvent {
            parent_run_id: RunId::new(),
            child_run_id: RunId::new(),
            event: Box::new(text("root")),
        },
        text("root"),
        end(Some(StopReason::MaxTokens)),
        text("root"),
        start(),
        text("root"),
        E::RunRestarted { attempt: 1 },
        text("root"),
        start(),
        update(
            "root",
            MessageDelta::ToolUseArgs {
                tool_use_id: "tool".into(),
                delta: "private".into(),
            },
        ),
        text("root"),
        start(),
        end(Some(StopReason::EndTurn)),
        text("root"),
        E::RunFailed {
            error: "validation".into(),
            kind: Default::default(),
            diagnostic: None,
        },
        start(),
        text("root"),
    ];
    let rows = row(&events);
    let changes: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|pair| pair[1]["type"].as_str())
        .collect();
    assert_eq!(
        changes,
        [
            "start", "append", "discard", "start", "append", "discard", "start", "discard",
            "start", "end", "discard", "start", "append", "discard"
        ]
    );
    rows
}
