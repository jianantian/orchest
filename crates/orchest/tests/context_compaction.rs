//! Reproducible public-API comparison. No network or provider credentials.
use orchest::events::RuntimeEvent;
use orchest::hook::{Hook, ModelHookAction, ModelHookContext};
use orchest::model::{
    ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
    RequestOptions, Role, StopReason, StreamEvent, TokenUsage, ToolDef,
};
use orchest::run::{AgentConfig, AgentRun, CompactionConfig};
use orchest::session::{InMemorySessionStore, SessionLog, SessionStore};
use orchest::tool::registry::ToolRegistry;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use tokio::sync::mpsc;

fn text(role: Role, s: &str) -> Message {
    Message {
        role,
        content: vec![ContentBlock::Text(s.into())],
    }
}
fn units(s: &str) -> u64 {
    static BPE: OnceLock<tiktoken_rs::CoreBPE> = OnceLock::new();
    BPE.get_or_init(|| tiktoken_rs::cl100k_base().unwrap())
        .encode_ordinary(s)
        .len() as u64
}
struct CurrentState;
#[async_trait::async_trait]
impl Hook for CurrentState {
    async fn before_model(&self, ctx: &mut ModelHookContext) -> ModelHookAction {
        ctx.messages
            .push(text(Role::User, "available documents: B"));
        ModelHookAction::Continue
    }
}

#[derive(Default)]
struct Metrics {
    input: u64,
    output: u64,
    summaries: u32,
    requests: Vec<Vec<Message>>,
}
#[derive(Default)]
struct Fixture(Mutex<Metrics>);
#[async_trait::async_trait]
impl ModelAdapter for Fixture {
    fn provider_name(&self) -> &str {
        "offline"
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
        tx: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let mut data = self.0.lock().unwrap();
        let result = if tx.is_none() {
            data.summaries += 1;
            "prior research completed"
        } else {
            data.requests.push(messages.to_vec());
            "done"
        };
        let input_tokens = units(&serde_json::to_string(messages).unwrap());
        let output_tokens = units(result);
        data.input += input_tokens;
        data.output += output_tokens;
        Ok(ModelResponse {
            content: vec![ContentBlock::Text(result.into())],
            usage: TokenUsage {
                input_tokens,
                output_tokens,
                ..Default::default()
            },
            stop_reason: StopReason::EndTurn,
            option_adjustments: vec![],
        })
    }
}

async fn sample(rebuild: bool) -> [u64; 5] {
    let store = Arc::new(InMemorySessionStore::new());
    let model = Arc::new(Fixture::default());
    let mut config = AgentConfig::builder("agent", "fixture")
        .system_prompt("report")
        .enable_compaction(CompactionConfig {
            threshold: 0.1,
            recent_messages: 3,
        })
        .build()
        .unwrap()
        .with_session_store(store.clone(), "case");
    config.model.spec.context_window_size = Some(4096);
    if rebuild {
        config = config.with_hook(Arc::new(CurrentState));
    }
    let docs = " document".repeat(800);
    let mut history = vec![text(Role::User, "scope A"), text(Role::Assistant, "OK")];
    if !rebuild {
        history.push(text(Role::User, &docs));
        history.push(text(Role::Assistant, "read"));
    }
    history.extend([
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "fetch".into(),
                name: "read".into(),
                input: serde_json::json!({}),
            }],
        },
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: "fetch".into(),
                content: serde_json::json!("OK"),
            }],
        },
    ]);
    let correction = text(Role::User, "change scope to B");
    let start = Instant::now();
    let (run, mut rx) = AgentRun::start_with_messages(
        config.clone(),
        history,
        "change scope to B".into(),
        model.clone(),
        ToolRegistry::new(),
    );
    let mut elapsed = None;
    while let Some(e) = rx.recv().await {
        if matches!(e, RuntimeEvent::RunCompleted { .. }) {
            elapsed = Some(start.elapsed().as_micros() as u64);
        }
    }
    run.wait().await;
    let log = store.read("case", 1).await.unwrap();
    let bytes = serde_json::to_vec(&log).unwrap().len() as u64;
    let projection = SessionLog::from_events(log).unwrap();
    assert!(projection.messages().contains(&correction));
    assert!(!serde_json::to_string(projection.messages())
        .unwrap()
        .contains("available documents"));
    let (run, mut rx) = AgentRun::resume_with_input(
        config,
        "continue".into(),
        model.clone(),
        ToolRegistry::new(),
    )
    .await
    .unwrap();
    while rx.recv().await.is_some() {}
    run.wait().await;
    let data = model.0.lock().unwrap();
    assert_eq!(data.requests.len(), 2);
    for messages in &data.requests {
        assert!(messages.contains(&correction));
        assert!(messages.windows(2).any(|w|matches!((&w[0].content[0],&w[1].content[0]),
            (ContentBlock::ToolUse{id,..},ContentBlock::ToolResult{tool_use_id,..}) if id=="fetch" && id==tool_use_id)));
        assert_eq!(
            messages.contains(&text(Role::User, "available documents: B")),
            rebuild
        );
    }
    assert_eq!(data.summaries, u32::from(!rebuild));
    [
        data.summaries.into(),
        data.input,
        data.output,
        elapsed.unwrap(),
        bytes,
    ]
}

#[tokio::test]
async fn compare_history_and_rebuild() {
    for rebuild in [false, true] {
        let _warmup = sample(rebuild).await;
        for _ in 0..11 {
            println!("CC_SAMPLE {rebuild} {:?}", sample(rebuild).await);
        }
    }
}
