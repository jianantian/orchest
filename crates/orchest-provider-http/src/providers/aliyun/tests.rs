use super::*;
use crate::chat::ChatAdapter;
use crate::providers::anthropic::test_util::*;
use crate::test_env::{lock_env, EnvVarGuard};
use crate::{CompatibilityPolicy, RequestOptions, StreamEvent, ThinkingLevel};

fn make_adapter(api_url: &str) -> ChatAdapter {
    ChatAdapter::for_test("aliyun", "qwen4-max", api_url, 4096)
}

#[test]
fn entry_registered() {
    let entry = crate::protocol::provider_entry("aliyun").expect("aliyun entry");
    assert_eq!(entry.protocols, &[crate::protocol::Protocol::Chat]);
    assert_eq!(entry.default_api_key_env, "DASHSCOPE_API_KEY");
}

#[test]
fn default_api_url() {
    assert_eq!(
        super::resolve_url(None).unwrap(),
        "https://cn-beijing.maas.qianwenaiapi.com/compatible-mode/v1/chat/completions"
    );
}

#[test]
fn url_normalization_forms() {
    // Full endpoint stays untouched (trailing slash trimmed).
    assert_eq!(
        super::resolve_url(Some(
            "https://cn-beijing.maas.qianwenaiapi.com/compatible-mode/v1/chat/completions/"
        ))
        .unwrap(),
        "https://cn-beijing.maas.qianwenaiapi.com/compatible-mode/v1/chat/completions"
    );
    // A /v1-terminated base (including the legacy DashScope domain) only
    // needs the canonical path appended.
    assert_eq!(
        super::resolve_url(Some("https://dashscope.aliyuncs.com/compatible-mode/v1")).unwrap(),
        "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions"
    );
    // A bare service root gets the full compatible-mode path.
    assert_eq!(
        super::resolve_url(Some("https://example.maas.qianwenaiapi.com")).unwrap(),
        "https://example.maas.qianwenaiapi.com/compatible-mode/v1/chat/completions"
    );
    assert!(super::resolve_url(Some("   ")).is_err());
}

#[test]
fn env_var_resolution() {
    // Remove DASHSCOPE_API_KEY so the test is deterministic regardless of
    // ambient shell configuration.
    let _env_lock = lock_env();
    let _key = EnvVarGuard::remove("DASHSCOPE_API_KEY");

    let config = orchest_provider_core::registry::ProviderConfig::new("aliyun", "qwen4-max");
    let result = super::resolve_api_key(&config);
    assert!(result.is_err());
    assert_eq!(result.unwrap_err().code.as_deref(), Some("missing_api_key"));

    // An explicit key wins over the (absent) environment.
    let config = config.with_api_key("sk-explicit");
    assert_eq!(super::resolve_api_key(&config).unwrap(), "sk-explicit");
}

#[test]
fn thinking_off_sends_enable_thinking_false() {
    let adapter = make_adapter("http://localhost");
    let opts = RequestOptions {
        thinking: ThinkingLevel::Off,
        thinking_budget_tokens: Some(1024),
        ..Default::default()
    };
    let (body, _) = adapter
        .request_body_for_test(&[], &[], &opts)
        .expect("body");
    assert_eq!(body["enable_thinking"], false);
    // Budget is inert without thinking — never sent.
    assert!(body.get("thinking_budget").is_none());
    assert!(body.get("reasoning_effort").is_none());
    assert!(body.get("thinking").is_none());
}

#[test]
fn every_non_off_level_enables_thinking() {
    let adapter = make_adapter("http://localhost");
    for level in [
        ThinkingLevel::Minimal,
        ThinkingLevel::Low,
        ThinkingLevel::Medium,
        ThinkingLevel::High,
        ThinkingLevel::XHigh,
        ThinkingLevel::Max,
    ] {
        let opts = RequestOptions {
            thinking: level,
            ..Default::default()
        };
        let (body, _) = adapter
            .request_body_for_test(&[], &[], &opts)
            .expect("body");
        assert_eq!(body["enable_thinking"], true, "level {level:?}");
        // No wire effort dial exists — nothing else may leak.
        assert!(body.get("reasoning_effort").is_none(), "level {level:?}");
        assert!(body.get("thinking").is_none(), "level {level:?}");
    }
}

#[test]
fn thinking_budget_sent_when_enabled() {
    let adapter = make_adapter("http://localhost");
    let opts = RequestOptions {
        thinking: ThinkingLevel::High,
        thinking_budget_tokens: Some(2048),
        ..Default::default()
    };
    let (body, _) = adapter
        .request_body_for_test(&[], &[], &opts)
        .expect("body");
    assert_eq!(body["enable_thinking"], true);
    assert_eq!(body["thinking_budget"], 2048);
}

#[test]
fn sampling_passes_in_both_modes() {
    let adapter = make_adapter("http://localhost");
    for level in [ThinkingLevel::Off, ThinkingLevel::High] {
        let opts = RequestOptions {
            thinking: level,
            temperature: Some(0.5),
            top_p: Some(0.75),
            ..Default::default()
        };
        let (body, _) = adapter
            .request_body_for_test(&[], &[], &opts)
            .expect("body");
        assert_eq!(body["temperature"], 0.5, "level {level:?}");
        assert_eq!(body["top_p"], 0.75, "level {level:?}");
    }
}

#[test]
fn cache_long_degrades_to_auto() {
    let adapter = make_adapter("http://localhost");
    let opts = RequestOptions {
        thinking: ThinkingLevel::Off,
        cache_policy: crate::CachePolicy::Long,
        ..Default::default()
    };
    let (_, adjustments) = adapter
        .request_body_for_test(&[], &[], &opts)
        .expect("body");
    assert!(adjustments
        .iter()
        .any(|a| a.reason == "aliyun_cache_automatic"));
}

#[tokio::test]
async fn include_thinking_false_strict_errors() {
    let adapter = make_adapter("http://localhost:1");
    let opts = RequestOptions {
        thinking: ThinkingLevel::High,
        include_thinking: false,
        compatibility_policy: CompatibilityPolicy::Strict,
        ..Default::default()
    };
    let err = adapter
        .complete(&[], &[], &opts, None)
        .await
        .expect_err("should fail");
    assert_eq!(
        err.code.as_deref(),
        Some("unsupported_reasoning_output_exclusion")
    );
}

#[tokio::test]
async fn include_thinking_false_coerce_reports_adjustment() {
    let api_url = serve_sse_once(
        r#"data: {"choices":[{"delta":{"content":"ok"},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":2}}

data: [DONE]

"#,
    )
    .await;

    let adapter = make_adapter(&api_url);
    let opts = RequestOptions {
        thinking: ThinkingLevel::High,
        include_thinking: false,
        compatibility_policy: CompatibilityPolicy::Coerce,
        ..Default::default()
    };
    let response = adapter
        .complete(&[], &[], &opts, None)
        .await
        .expect("should succeed");
    assert!(response
        .option_adjustments
        .iter()
        .any(|a| a.reason == "thinking_disabled_for_output_exclusion"));
}

#[tokio::test]
async fn streams_reasoning_content_as_thinking_events() {
    let api_url = serve_sse_once(
        r#"data: {"choices":[{"delta":{"reasoning_content":"hmm"}}]}

data: {"choices":[{"delta":{"content":"ok"},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":2,"prompt_tokens_details":{"cached_tokens":3},"completion_tokens_details":{"reasoning_tokens":1}}}

data: [DONE]

"#,
    )
    .await;

    let adapter = make_adapter(&api_url);
    let opts = RequestOptions {
        thinking: ThinkingLevel::Medium,
        ..Default::default()
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let response = adapter
        .complete(&[], &[], &opts, Some(tx))
        .await
        .expect("complete");

    let mut thinking = String::new();
    let mut text = String::new();
    while let Ok(ev) = rx.try_recv() {
        match ev {
            StreamEvent::Thinking { delta } => thinking.push_str(&delta),
            StreamEvent::Text { delta } => text.push_str(&delta),
            _ => {}
        }
    }
    assert_eq!(thinking, "hmm");
    assert_eq!(text, "ok");
    assert_eq!(response.usage.reasoning_tokens, 1);
    assert_eq!(response.usage.cache_read_tokens, 3);
    assert_eq!(response.usage.cache_write_tokens, 0);
}

#[test]
fn capabilities_from_catalog() {
    let adapter = make_adapter("http://localhost");
    let caps = adapter.capabilities();
    assert!(caps.streaming && caps.tool_use && caps.parallel_tool_use);
    assert!(caps.reasoning.supported);
    assert!(caps.reasoning.budget_tokens);
    assert!(!caps.reasoning.output_exclusion);
    assert!(caps.reasoning.efforts.contains(&ThinkingLevel::Medium));
    assert!(caps.prompt_cache.supported);
    assert!(!caps.prompt_cache.explicit_breakpoints);
    assert_eq!(caps.context_window_size, Some(1_000_000));
    assert_eq!(caps.max_output_tokens, Some(128_000));
    assert_eq!(
        caps.pricing.as_ref().map(|p| p.currency.as_str()),
        Some("CNY")
    );
}
