//! Public consumer driver: live provider or separate-process SQLite journeys.
use std::sync::Arc;

use async_trait::async_trait;
use orchest::events::RuntimeEvent;
use orchest::model::{
    ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
    RequestOptions, StopReason, StreamEvent, TokenUsage,
};
use orchest::run::{AgentConfig, AgentRun};
use orchest::session::{SessionError, SessionLog, SessionStore, SqliteSessionStore};
use orchest::tool::{
    registry::ToolRegistry, Approval, JsonSchema, Tool, ToolContext, ToolDef, ToolError,
    ToolMetadata, ToolOutput,
};
use serde_json::{json, Value};
use tokio::sync::mpsc;

struct RecordProbe {
    schema: Value,
    metadata: ToolMetadata,
}

#[async_trait]
impl Tool for RecordProbe {
    fn name(&self) -> &str {
        "record_probe"
    }
    fn description(&self) -> &str {
        "Write the supplied nonce to the verification journal exactly once."
    }
    fn input_schema(&self) -> &JsonSchema {
        &self.schema
    }
    fn output_schema(&self) -> Option<&JsonSchema> {
        None
    }
    fn metadata(&self) -> &ToolMetadata {
        &self.metadata
    }
    async fn execute(&self, input: Value, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        // This owned verification file is the tool's actual side effect.
        let nonce = input["nonce"].as_str().unwrap_or_default();
        let result = json!({"nonce": nonce});
        tokio::fs::write("journal.json", result.to_string())
            .await
            .map_err(|e| ToolError::fatal(e.to_string()))?;
        Ok(ToolOutput::Immediate(result))
    }
}

struct MemoryModel {
    resumed: bool,
}

#[async_trait]
impl ModelAdapter for MemoryModel {
    fn provider_name(&self) -> &str {
        "verification"
    }
    fn model_name(&self) -> &str {
        "memory"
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
        // The marker must arrive through persisted user history; it is not
        // supplied to this new adapter when the second process starts.
        let marker = messages
            .iter()
            .flat_map(|m| &m.content)
            .find_map(|b| {
                if let ContentBlock::Text(text) = b {
                    text.strip_prefix("Remember marker: ").map(str::to_owned)
                } else {
                    None
                }
            })
            .ok_or_else(|| ModelError::internal("persisted marker missing", "missing_history"))?;
        if self.resumed
            && !messages
                .iter()
                .flat_map(|m| &m.content)
                .any(|b| matches!(b, ContentBlock::Text(t) if t == "stored"))
        {
            return Err(ModelError::internal(
                "persisted assistant history missing",
                "missing_history",
            ));
        }
        let text = if self.resumed {
            format!("restored:{marker}")
        } else {
            "stored".into()
        };
        let usage = TokenUsage {
            input_tokens: 10,
            output_tokens: 5,
            ..Default::default()
        };
        if let Some(tx) = tx {
            let _ = tx
                .send(StreamEvent::Text {
                    delta: text.clone(),
                })
                .await;
            let _ = tx
                .send(StreamEvent::Done {
                    usage: usage.clone(),
                })
                .await;
        }
        Ok(ModelResponse {
            content: vec![ContentBlock::Text(text)],
            usage,
            stop_reason: StopReason::EndTurn,
            option_adjustments: vec![],
        })
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mode = std::env::args().nth(1).ok_or("mode required")?;
    let (handle, mut events) = if mode == "live" {
        let model = std::env::var("VERIFY_MODEL")?;
        let nonce = std::env::var("VERIFY_NONCE")?;
        let adapter = Arc::from(orchest_provider::create_adapter_from_config(
            orchest_provider::ProviderRuntimeConfig {
                model: model.clone(),
                api_key: None,
                api_key_env: Some("VERIFY_API_KEY".into()),
                api_url: std::env::var("VERIFY_API_URL").ok(),
                max_tokens: Some(1024),
            },
        )?);
        let config = AgentConfig::builder("verify-rust-live", model)
            .system_prompt("Call record_probe exactly once with the user's nonce. After the tool succeeds, reply with that exact nonce. Do not invent tool results.")
            .max_steps(4).build()?;
        let mut tools = ToolRegistry::new();
        tools.register(Arc::new(RecordProbe {
            schema: json!({"type":"object","properties":{"nonce":{"type":"string"}},"required":["nonce"]}),
            metadata: ToolMetadata { effects: orchest::tool::ToolEffects::of([orchest::tool::ToolEffect::WriteWorkspace]), approval: Approval::Never, ..Default::default() },
        }))?;
        AgentRun::start(
            config,
            format!("Record nonce: {nonce}").into(),
            adapter,
            tools,
        )
    } else {
        let store: Arc<dyn SessionStore> = Arc::new(SqliteSessionStore::open("session.sqlite")?);
        let session = "verify-restart";
        if mode == "inspect" {
            let log = SessionLog::from_events(store.read(session, 1).await?)?;
            let projection = log.projection();
            println!(
                "{}",
                json!({"projection": {"run_id": projection.run_id,
                "messages": projection.messages, "step": projection.step,
                "budget_used": projection.budget_used}, "events": log.events(),
                "meta": store.get_meta(session).await?})
            );
            return Ok(());
        }
        if mode == "save" {
            if !store.read(session, 1).await?.is_empty() {
                return Err("session is not empty".into());
            }
            let config = AgentConfig::builder("verify-restart", "verification/memory")
                .max_steps(4)
                .session_store(store, session)
                .build()?;
            AgentRun::start(
                config,
                format!("Remember marker: {}", std::env::var("VERIFY_NONCE")?).into(),
                Arc::new(MemoryModel { resumed: false }),
                ToolRegistry::new(),
            )
        } else if mode == "resume" {
            let unconfigured =
                AgentConfig::builder("verify-restart", "verification/memory").build()?;
            if !matches!(
                AgentRun::resume(
                    unconfigured,
                    Arc::new(MemoryModel { resumed: true }),
                    ToolRegistry::new()
                )
                .await,
                Err(SessionError::NotConfigured)
            ) {
                return Err("unconfigured session resume did not return NotConfigured".into());
            }
            println!("{}", json!({"precondition":"missing_store_rejected"}));
            let config = AgentConfig::builder("verify-restart", "verification/memory")
                .max_steps(4)
                .session_store(store, session)
                .build()?;
            AgentRun::resume_with_input(
                config,
                "Recall the original marker.".into(),
                Arc::new(MemoryModel { resumed: true }),
                ToolRegistry::new(),
            )
            .await?
        } else {
            return Err("unknown mode".into());
        }
    };
    println!(
        "{}",
        json!({"identity":{"pid":std::process::id(),"run_id":handle.run_id,"mode":mode}})
    );
    let mut completed = false;
    let mut failed = false;
    while let Some(event) = events.recv().await {
        completed |= matches!(&event, RuntimeEvent::RunCompleted { .. });
        failed |= matches!(
            &event,
            RuntimeEvent::RunFailed { .. } | RuntimeEvent::RunAborted { .. }
        );
        println!("{}", json!({"event":event}));
    }
    handle.wait().await;
    if !completed || failed {
        return Err("run did not complete successfully".into());
    }
    Ok(())
}
