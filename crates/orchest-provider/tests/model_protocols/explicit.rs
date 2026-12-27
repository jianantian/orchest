use super::{events, exchange, roundtrip, Api, RequestOptions, TcpListener, ThinkingLevel};
use orchest_protocol::{CapabilitySource, CompatibilityPolicy};
use orchest_provider::routing::bind_explicit;
use std::time::Duration;
use tokio::time::timeout;

const KEY: &str = "private-test-credential";
const MODEL: &str = "vendor/org/model-123";
const APIS: [(Api, &str); 2] = [(Api::Responses, "responses"), (Api::Messages, "messages")];

#[test]
fn invalid_bindings_fail_locally() {
    let root = "https://example.invalid/v1";
    for (api, url, key, model) in [
        (Api::Chat, root, KEY, MODEL),
        (Api::Messages, root, " ", MODEL),
        (Api::Responses, root, "bad\nkey", MODEL),
        (Api::Responses, root, KEY, " "),
        (
            Api::Responses,
            "https://example.invalid/responses/",
            KEY,
            MODEL,
        ),
        (
            Api::Messages,
            "https://example.invalid/v1/messages",
            KEY,
            MODEL,
        ),
        (
            Api::Messages,
            "https://example.invalid/?key=private-test-credential",
            KEY,
            MODEL,
        ),
        (
            Api::Responses,
            "https://private-test-credential@example.invalid",
            KEY,
            MODEL,
        ),
        (Api::Messages, "file:///tmp/model", KEY, MODEL),
    ] {
        let err = bind_explicit(api, url, key, model).err().unwrap();
        assert!(!format!("{err:?}").contains(KEY));
    }
}

#[tokio::test]
async fn tool_roundtrip_without_listing() {
    for (api, suffix) in APIS {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}/team/proxy/v2///", listener.local_addr().unwrap());
        let adapter = bind_explicit(api, &root, KEY, MODEL).unwrap();
        assert_eq!(adapter.model_name(), MODEL);
        let caps = adapter.capabilities();
        assert_eq!(caps.source, CapabilitySource::Assumed);
        assert!(caps.streaming && caps.tool_use);
        assert!(!caps.reasoning.supported && !caps.parallel_tool_use);
        assert!(
            caps.context_window_size.is_none()
                && caps.max_output_tokens.is_none()
                && caps.pricing.is_none()
        );
        let serve = async {
            for first in [true, false] {
                let (headers, body) = exchange(&listener, &events(api, first), "200 OK").await;
                assert!(headers.starts_with(&format!("POST /team/proxy/v2/{suffix} ")));
                assert_eq!(headers.matches(KEY).count(), 1);
                assert_eq!(body["model"], MODEL);
                assert_eq!(body["stream"], true);
                assert!(!body.to_string().contains("cache_control"));
                assert!(body["tools"].is_array());
                assert!(body.get("reasoning").is_none() && body.get("thinking").is_none());
                if api == Api::Messages {
                    assert!(headers.contains(&format!("x-api-key: {KEY}\r\n")));
                    assert!(headers.contains("anthropic-version: 2023-06-01\r\n"));
                    assert!(!headers.contains("authorization:"));
                    if !first {
                        assert_eq!(body["messages"][2]["content"][0]["tool_use_id"], "c1");
                    }
                } else {
                    assert!(headers.contains(&format!("authorization: Bearer {KEY}\r\n")));
                    assert!(
                        !headers.contains("x-api-key:") && !headers.contains("anthropic-version:")
                    );
                    if !first {
                        assert_eq!(body["input"][3]["type"], "function_call_output");
                        assert_eq!(body["input"][3]["call_id"], "c1");
                    }
                }
            }
        };
        timeout(Duration::from_secs(5), async {
            let opts = RequestOptions::default();
            tokio::join!(serve, roundtrip(adapter.as_ref(), &opts, None));
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn default_effort_adjustment_is_visible_even_for_known_model_names() {
    for (api, _) in APIS {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}/v1", server.local_addr().unwrap());
        let adapter = bind_explicit(api, &root, KEY, "gpt-6-luna").unwrap();
        assert!(adapter.capabilities().context_window_size.is_none());
        let opts = RequestOptions::default();
        let frames = events(api, false);
        let (_, result) = tokio::join!(
            exchange(&server, &frames, "200 OK"),
            adapter.complete(&[], &[], &opts, None)
        );
        let changes = result.unwrap().option_adjustments;
        assert!(changes.iter().any(|c| c.option == "thinking"
            && c.requested == serde_json::json!(ThinkingLevel::Medium)
            && c.applied == serde_json::json!(ThinkingLevel::Off)));
    }
}

#[tokio::test]
async fn rejects_unverified_options_before_io() {
    for (api, _) in APIS {
        let adapter = bind_explicit(api, "http://127.0.0.1:1", KEY, MODEL).unwrap();
        for opts in [
            RequestOptions {
                compatibility_policy: CompatibilityPolicy::Strict,
                ..Default::default()
            },
            RequestOptions {
                thinking: ThinkingLevel::High,
                ..Default::default()
            },
            RequestOptions {
                cache_policy: orchest_protocol::CachePolicy::Long,
                ..Default::default()
            },
            RequestOptions {
                thinking_budget_tokens: Some(100),
                ..Default::default()
            },
        ] {
            let err = adapter.complete(&[], &[], &opts, None).await.unwrap_err();
            assert_eq!(err.code.as_deref(), Some("route_mismatch"));
        }
    }
}

#[tokio::test]
async fn failures_do_not_redirect_retry_or_echo_credentials() {
    for (api, suffix) in APIS {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let adapter = bind_explicit(api, &root, KEY, MODEL).unwrap();
        let opts = RequestOptions {
            thinking: ThinkingLevel::Off,
            ..Default::default()
        };
        for (status, body) in [
            (401, KEY),
            (403, KEY),
            (302, KEY),
            (307, KEY),
            (308, KEY),
            (200, "data: private-test-credential\n\n"),
            (200, "data: {}\n\n"),
        ] {
            let status_line = format!("{status} Test\r\nLocation: {root}/stolen");
            let ((headers, _), result) = timeout(Duration::from_secs(3), async {
                tokio::join!(
                    exchange(&listener, body, &status_line),
                    adapter.complete(&[], &[], &opts, None)
                )
            })
            .await
            .unwrap();
            assert!(headers.starts_with(&format!("POST /{suffix} ")));
            let err = result.unwrap_err();
            assert_eq!(err.status, (status != 200).then_some(status));
            assert!(!format!("{err:?} {err}").contains(KEY));
            assert!(err.upstream.is_none());
        }
    }
}
