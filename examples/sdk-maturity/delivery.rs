//! A text-only consumer. Streamed text belongs to a disposable preview.
use orchest::{
    events::RuntimeEvent,
    model::{ProviderRuntimeConfig, StopReason, StreamEvent},
    run::{AgentConfig, AgentRun, Cancellation, RetryPolicy, RunOutcome},
    tool::registry::ToolRegistry,
};
use orchest_provider::create_adapter_from_config;
use serde_json::json;

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let url = args.next().unwrap();
    let model = "anthropic/claude-sonnet-4-6";
    let adapter = create_adapter_from_config(ProviderRuntimeConfig {
        model: model.into(),
        api_key: Some("loopback".into()),
        api_key_env: None,
        api_url: Some(url),
        max_tokens: Some(128),
    })
    .unwrap();
    let adapter: std::sync::Arc<dyn orchest::model::ModelAdapter> = adapter.into();
    for case in args {
        let mut config = AgentConfig::builder("delivery", model)
            .system_prompt("Reply briefly.")
            .build()
            .unwrap();
        config.retry_policy = Some(RetryPolicy::recommended());
        let (handle, mut events) = AgentRun::start(
            config,
            case.as_str().into(),
            adapter.clone(),
            ToolRegistry::new(),
        );
        let mut preview = None;
        while let Some(event) = events.recv().await {
            if let RuntimeEvent::ModelStreamChunk {
                delta: StreamEvent::Text { delta },
            } = event
            {
                if preview.is_none() && !delta.is_empty() {
                    preview = Some(delta);
                    if case == "cancel" {
                        assert!(handle.cancel(Cancellation::user()));
                    }
                }
            }
        }
        let (result, delivered) = match handle.outcome() {
            Ok(RunOutcome::Completed {
                output,
                stop_reason,
            }) => {
                let text = output.as_str().filter(|s| !s.trim().is_empty());
                let accepted = text.filter(|_| stop_reason == StopReason::EndTurn);
                (json!(stop_reason), json!(accepted))
            }
            Ok(RunOutcome::Failed { .. }) => (json!("failed"), json!(null)),
            Ok(RunOutcome::Aborted { cancel_reason, .. }) => (json!(cancel_reason), json!(null)),
            Ok(RunOutcome::WaitingForApproval { .. }) => (json!("waiting"), json!(null)),
            _ => (json!("unknown"), json!(null)),
        };
        println!("{}", json!([case, preview, result, delivered]));
    }
}
