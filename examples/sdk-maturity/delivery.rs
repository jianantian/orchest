//! A text-only consumer. Streamed text belongs to a disposable preview.
mod feedback;
#[cfg(all(test, unix))]
mod feedback_window;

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
    let feedback = feedback::Feedback::new([0, 10, 0], true);
    let publisher = std::env::var_os("FIXTURE_FEEDBACK_PATH")
        .map(|path| feedback.publish(path.into(), std::time::Duration::from_secs(1)));
    for case in args {
        let mut observation = feedback.begin();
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
            observation.observe(&event);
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
        let outcome = handle.outcome();
        let (result, delivered) = match &outcome {
            Ok(RunOutcome::Completed {
                output,
                stop_reason,
            }) => {
                let text = output.as_str().filter(|s| !s.trim().is_empty());
                let accepted = text.filter(|_| *stop_reason == StopReason::EndTurn);
                (json!(stop_reason), json!(accepted))
            }
            Ok(RunOutcome::Failed { .. }) => (json!("failed"), json!(null)),
            Ok(RunOutcome::Aborted { cancel_reason, .. }) => (json!(cancel_reason), json!(null)),
            Ok(RunOutcome::WaitingForApproval { .. }) => (json!("waiting"), json!(null)),
            _ => (json!("unknown"), json!(null)),
        };
        let verdict =
            matches!(outcome, Ok(RunOutcome::Completed { .. })).then_some(!delivered.is_null());
        observation.finish(outcome.as_ref().ok(), verdict);
        println!("{}", json!([case, preview, result, delivered]));
    }
    if publisher.is_some_and(|worker| worker.and_then(feedback::Publisher::close).is_err()) {
        eprintln!("feedback unavailable");
    }
}
