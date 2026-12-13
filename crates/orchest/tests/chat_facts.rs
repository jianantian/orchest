//! Runtime and provider-wall coverage for deployment-scoped Chat facts.
use std::sync::Arc;

use orchest::budget::{BudgetConfig, BudgetGuard};
use orchest::events::RuntimeEvent;
use orchest::model::{ModelAdapter, StreamEvent};
use orchest::run::{AgentConfig, AgentRun};
use orchest::tool::registry::ToolRegistry;
use orchest_protocol::{ModelPricing, RequestOptions};
use orchest_provider::{
    create_adapter_from_config, create_adapter_with_facts, ChatModelFacts, ProviderRuntimeConfig,
};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

const MODEL: &str = "openai/chat/private/Team/vNext";

fn config(endpoint: String, key: &str) -> ProviderRuntimeConfig {
    ProviderRuntimeConfig {
        model: MODEL.into(),
        api_key: Some(key.into()),
        api_key_env: None,
        api_url: Some(endpoint),
        max_tokens: None,
    }
}

// Only POST /v1/chat/completions exists. Any discovery request fails the test.
async fn service(key: &'static str) -> (String, tokio::task::JoinHandle<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut headers).await.unwrap(), 0);
        }
        assert!(headers.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
        assert!(headers
            .lines()
            .any(|s| s.eq_ignore_ascii_case(&format!("authorization: Bearer {key}"))));
        let size = headers
            .lines()
            .find_map(|s| {
                let (name, value) = s.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().unwrap())
            })
            .unwrap();
        let mut body = vec![0; size];
        reader.read_exact(&mut body).await.unwrap();
        let request: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(request["model"], "private/Team/vNext");
        assert_eq!(request["stream"], true);
        let sse = r#"data: {"choices":[{"delta":{"content":"hello"},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":5}}

data: [DONE]

"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
            sse.len()
        );
        reader
            .get_mut()
            .write_all(response.as_bytes())
            .await
            .unwrap();
        request
    });
    (url, task)
}

#[tokio::test]
async fn runtime_preserves_unknown_cost_and_respects_explicit_context() {
    let (url, request) = service("runtime").await;
    let adapter: Arc<dyn ModelAdapter> =
        Arc::from(create_adapter_from_config(config(url, "runtime")).unwrap());
    let mut cfg = AgentConfig::builder("chat", MODEL)
        .max_cost_usd(0.0)
        .build()
        .unwrap();
    let prompt = " hello".repeat(130_000);
    let (handle, mut events) = AgentRun::start(
        cfg.clone(),
        prompt.clone().into(),
        adapter.clone(),
        ToolRegistry::new(),
    );
    let mut first = None;
    let mut usage = None;
    let mut completed = false;
    while let Some(event) = events.recv().await {
        match event {
            RuntimeEvent::ModelStreamChunk {
                delta: StreamEvent::Text { delta },
            } => {
                first.get_or_insert(delta);
            }
            RuntimeEvent::ModelCallCompleted { tokens, .. } => usage = Some(tokens),
            RuntimeEvent::RunCompleted { output, .. } => {
                assert_eq!(output, "hello");
                completed = true;
            }
            RuntimeEvent::RunFailed { error, .. } => panic!("{error}"),
            _ => {}
        }
    }
    handle.wait().await;
    assert!(completed);
    assert_eq!(first.as_deref(), Some("hello"));
    let body = request.await.unwrap();
    assert!(body.get("max_completion_tokens").is_none());
    assert!(body["messages"].to_string().contains(&prompt));
    let tokens = usage.unwrap();
    assert_eq!(
        (tokens.input_tokens, tokens.output_tokens, tokens.cost_usd),
        (10, 5, None)
    );
    let mut guard = BudgetGuard::new(BudgetConfig {
        max_cost_usd: Some(0.0),
        ..Default::default()
    });
    guard.record_model_call(&tokens);
    assert_eq!(guard.usage().tokens_used, 15);
    assert_eq!(guard.usage().cost_usd, 0.0);
    assert!(guard.check().is_none());

    cfg.model.spec.context_window_size = Some(128_000);
    let (handle, mut events) = AgentRun::start(cfg, prompt.into(), adapter, ToolRegistry::new());
    let mut blocked = false;
    while let Some(event) = events.recv().await {
        if let RuntimeEvent::RunFailed { error, .. } = event {
            blocked = error.contains("context window exceeded");
        }
    }
    handle.wait().await;
    assert!(blocked);
}

#[tokio::test]
async fn concurrent_deployments_keep_limits_credentials_and_rates_separate() {
    let (a, req_a) = service("free").await;
    let (b, req_b) = service("paid").await;
    let build = |url, key, window, price| {
        create_adapter_with_facts(
            config(url, key),
            ChatModelFacts {
                context_window_size: Some(window),
                max_output_tokens: Some(100),
                pricing: Some(ModelPricing::flat_text("USD", price, price)),
            },
        )
        .unwrap()
    };
    let free = build(a, "free", 200, 0.0);
    let paid = build(b, "paid", 300, 1.0);
    let options = RequestOptions {
        max_tokens: Some(101),
        ..Default::default()
    };
    let err = free.complete(&[], &[], &options, None).await.unwrap_err();
    assert_eq!(err.code.as_deref(), Some("invalid_max_tokens"));
    let options = RequestOptions {
        max_tokens: Some(50),
        ..Default::default()
    };
    let (x, y) = tokio::join!(
        free.complete(&[], &[], &options, None),
        paid.complete(&[], &[], &options, None)
    );
    assert_eq!(free.capabilities().context_window_size, Some(200));
    assert_eq!(paid.capabilities().context_window_size, Some(300));
    assert_eq!(x.unwrap().usage.cost_usd, Some(0.0));
    assert!((y.unwrap().usage.cost_usd.unwrap() - 0.000015).abs() < 1e-15);
    let body = req_a.await.unwrap();
    assert_eq!(body["max_completion_tokens"], 50);
    assert_eq!(body, req_b.await.unwrap());
}
