//! Basic agent run — the smallest possible Orchest agent.
//!
//! Configures an Anthropic provider, registers one read-only tool, starts a
//! run, streams the model's output, and waits for completion.
//!
//! Run with:
//!   ANTHROPIC_API_KEY=sk-... cargo run --example basic_agent_run
//!
//! This example focuses on the minimal happy path: no hooks, guardrails,
//! sessions, handoffs, or watchers. See the other files in `examples/rust/`
//! for those advanced scenarios.

use std::sync::{Arc, LazyLock};

use async_trait::async_trait;
use orchest::events::RuntimeEvent;
use orchest::model::{ModelAdapter, StopReason, StreamEvent};
use orchest::run::{AgentConfig, AgentRun, RunOutcome};
use orchest::tool::registry::ToolRegistry;
use orchest::tool::{
    Approval, JsonSchema, Tool, ToolContext, ToolError, ToolMetadata, ToolOutput, ToolSource,
};
use serde_json::json;

// ── A minimal, read-only tool ───────────────────────────────────────────────
//
// A tool is any type implementing the `Tool` trait. `get_current_time` takes no
// arguments and has no side effects, so its approval level is `Never`.

struct CurrentTimeTool;

/// Share this fixed schema across instances. A tool can also borrow its own fields.
fn empty_object_schema() -> &'static JsonSchema {
    static SCHEMA: LazyLock<JsonSchema> =
        LazyLock::new(|| json!({ "type": "object", "properties": {} }));
    &SCHEMA
}

fn time_tool_metadata() -> &'static ToolMetadata {
    static META: LazyLock<ToolMetadata> = LazyLock::new(|| ToolMetadata {
        effects: orchest::tool::ToolEffects::NONE,
        approval: Approval::Never,
        execution_mode: orchest::tool::ToolExecutionMode::Normal,
        parallelism: orchest::tool::ToolParallelism::Serial,
        cost_hint: None,
        timeout: None,
        max_output_tokens: None,
        source: ToolSource::InProcess,
    });
    &META
}

#[async_trait]
impl Tool for CurrentTimeTool {
    fn name(&self) -> &str {
        "get_current_time"
    }

    fn description(&self) -> &str {
        "Return the current UTC time as an ISO-8601 string."
    }

    fn input_schema(&self) -> &JsonSchema {
        empty_object_schema()
    }

    fn output_schema(&self) -> Option<&JsonSchema> {
        None
    }

    fn metadata(&self) -> &ToolMetadata {
        time_tool_metadata()
    }

    async fn execute(
        &self,
        _input: serde_json::Value,
        _ctx: &ToolContext,
    ) -> Result<ToolOutput, ToolError> {
        // A real implementation would use `chrono`/`time`; for a starter example
        // a fixed value keeps the dependency footprint at zero.
        Ok(ToolOutput::Immediate(
            json!({ "utc": "2026-06-06T00:00:00Z" }),
        ))
    }
}

// ── Main ─────────────────────────────────────────────────────────────────────

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Configure a provider. The model string is `provider/model`; the API key
    //    is read from the ANTHROPIC_API_KEY environment variable.
    let model: Arc<dyn ModelAdapter> = Arc::from(orchest_provider::create_adapter_from_config(
        orchest_provider::ProviderRuntimeConfig {
            model: "anthropic/claude-sonnet-4-6".into(),
            api_key: None,
            api_key_env: Some("ANTHROPIC_API_KEY".into()),
            api_url: None,
            max_tokens: Some(1024),
        },
    )?);

    // 2. Register the tool into a registry.
    let mut registry = ToolRegistry::new();
    registry.register(Arc::new(CurrentTimeTool))?;

    // 3. Build the run configuration.
    let config = AgentConfig::builder("assistant", "anthropic/claude-sonnet-4-6")
        .system_prompt("You are a helpful assistant. Use tools when useful.")
        .max_steps(5)
        .build()?;

    // 4. Start the run. `start` returns a handle plus the event receiver.
    let (handle, mut rx) = AgentRun::start(config, "What time is it?".into(), model, registry);

    // 5. Consume events as they stream in, then wait for the run to finish.
    while let Some(event) = rx.recv().await {
        if let RuntimeEvent::ModelStreamChunk {
            delta: StreamEvent::Text { delta },
        } = event
        {
            eprint!("{delta}"); // disposable preview on stderr
        }
    }
    let outcome = handle.outcome()?;
    handle.wait().await;
    match outcome {
        RunOutcome::Completed {
            output,
            stop_reason: StopReason::EndTurn,
        } => {
            let text = output
                .as_str()
                .filter(|t| !t.trim().is_empty())
                .ok_or("empty or non-text")?;
            println!("{text}");
        }
        RunOutcome::Completed { stop_reason, .. } => {
            return Err(format!("Incomplete: {stop_reason:?}").into())
        }
        RunOutcome::Failed { .. } => return Err("run failed".into()),
        RunOutcome::Aborted { .. } => return Err("run aborted".into()),
        RunOutcome::WaitingForApproval { .. } => return Err("approval pending".into()),
        _ => return Err("unknown outcome".into()),
    }
    Ok(())
}
