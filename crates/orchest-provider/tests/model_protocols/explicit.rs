use super::{events, exchange, roundtrip, Api, RequestOptions, TcpListener, ThinkingLevel};
use orchest_protocol::{CapabilitySource, CompatibilityPolicy};
use orchest_provider::routing::{bind_explicit, bind_explicit_with_reasoning};
use serde_json::json;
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

#[tokio::test]
async fn isolated_failures_project_known_tokens_only() {
    use orchest_protocol::ModelFailureStage::{Http, Stream, Transport};
    for (api, _) in APIS {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let adapter = bind_explicit(api, &root, KEY, MODEL).unwrap();
        let opts = RequestOptions {
            thinking: ThinkingLevel::Off,
            ..Default::default()
        };
        let large = format!(
            r#"{{"error":{{"type":"invalid_request_error","message":"{}"}}}}"#,
            "x".repeat(16384)
        );
        for (status, body, stage, category, param) in [
            (400,r#"{"error":{"type":"invalid_request_error","param":"tools","message":"private-test-credential"}}"#,Http,Some("invalid_request_error"),Some("tools")),
            (429,r#"{"error":{"type":"private-test-credential","param":"private-test-credential"}}"#,Http,None,None),
            (400,r#"{"error":{"type":"invalid_request_error","type":"api_error"}}"#,Http,None,None),
            (400,large.as_str(),Http,None,None),
            (400,"{",Http,None,None),
            (200,"data: private-test-credential\n\n",Stream,None,None),
            (200,"data: {\"type\":\"error\",\"error\":{\"type\":\"api_error\",\"message\":\"private-test-credential\"}}\n\n",Stream,Some("api_error"),None),
        ] {
            let line = format!("{status} Test\r\nRetry-After: 7");
            let (_,result) = tokio::join!(exchange(&listener,body,&line),adapter.complete(&[], &[], &opts, None));
            let err = result.unwrap_err();
            let detail = err.diagnostic().unwrap();
            assert_eq!(detail.stage,stage);
            assert_eq!(detail.status,(stage==Http).then_some(status));
            assert_eq!(detail.category.as_deref(),category);
            assert_eq!(detail.parameter.as_deref(),param);
            assert_eq!(detail.retry_after_secs,(stage==Http).then_some(7));
            let text = format!("{err:?} {err}");
            assert!(!text.contains(KEY) && !text.contains(&root));
        }
        drop(listener);
        let err = adapter.complete(&[], &[], &opts, None).await.unwrap_err();
        assert_eq!(err.diagnostic().unwrap().stage, Transport);
        assert!(!format!("{err:?}").contains(&root));
    }
}

#[tokio::test]
async fn declared_effort_is_per_request_and_reports_only_wire_controls() {
    use ThinkingLevel::*;
    for (api, suffix) in APIS {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}/team/v1", server.local_addr().unwrap());
        let adapter =
            bind_explicit_with_reasoning(api, &root, KEY, MODEL, [Disabled, High]).unwrap();
        let caps = adapter.capabilities();
        assert_eq!(caps.source, CapabilitySource::Assumed);
        assert_eq!(caps.reasoning.efforts, [Disabled, High]);
        let strict = RequestOptions {
            thinking: Low,
            compatibility_policy: CompatibilityPolicy::Strict,
            ..Default::default()
        };
        let err = timeout(
            Duration::from_secs(1),
            adapter.complete(&[], &[], &strict, None),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code.as_deref(), Some("route_mismatch"));
        for (thinking, reason) in [
            (Medium, "undeclared_effort_omitted"),
            (Off, "provider_default"),
            (Disabled, "deployment_declared"),
            (High, "deployment_declared"),
            (Low, "undeclared_effort_omitted"),
        ] {
            let opts = RequestOptions {
                thinking,
                ..Default::default()
            };
            let frames = events(api, true);
            let tools = [super::tool()];
            let ((headers, body), result) = timeout(Duration::from_secs(5), async {
                tokio::join!(
                    exchange(&server, &frames, "200 OK"),
                    adapter.complete(&[], &tools, &opts, None)
                )
            })
            .await
            .unwrap();
            assert!(headers.starts_with(&format!("POST /team/v1/{suffix} ")));
            let expected = match (api, thinking) {
                (Api::Messages, High) => {
                    json!({"thinking":{"type":"enabled"},"output_config":{"effort":"high"}})
                }
                (Api::Messages, Disabled) => json!({"thinking":{"type":"disabled"}}),
                (Api::Responses, High) => json!({"reasoning":{"effort":"high"}}),
                (Api::Responses, Disabled) => json!({"reasoning":{"effort":"none"}}),
                _ => json!({}),
            };
            for key in ["thinking", "output_config", "reasoning"] {
                assert_eq!(body.get(key), expected.get(key));
            }
            let changes = result.unwrap().option_adjustments;
            let report = changes
                .iter()
                .find(|c| c.option == "reasoning_wire")
                .unwrap();
            assert_eq!(report.requested, json!(thinking));
            assert_eq!(report.applied, expected);
            assert_eq!(report.reason, reason);
            for private in [KEY, "trace", "opaque"] {
                assert!(!format!("{changes:?}").contains(private));
            }
        }
    }
}

#[tokio::test]
async fn declared_high_survives_streaming_tool_continuation() {
    for (api, suffix) in APIS {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}/team/v1", listener.local_addr().unwrap());
        let adapter =
            bind_explicit_with_reasoning(api, &root, KEY, MODEL, [ThinkingLevel::High]).unwrap();
        let opts = RequestOptions {
            thinking: ThinkingLevel::High,
            compatibility_policy: CompatibilityPolicy::Strict,
            ..Default::default()
        };
        let serve = async {
            for first in [true, false] {
                let (headers, body) = exchange(&listener, &events(api, first), "200 OK").await;
                assert!(headers.starts_with(&format!("POST /team/v1/{suffix} ")));
                assert_eq!(body["model"], MODEL);
                assert_eq!(body["stream"], true);
                assert!(body["tools"].is_array());
                if api == Api::Messages {
                    assert_eq!(body["thinking"], json!({"type":"enabled"}));
                    assert_eq!(body["output_config"], json!({"effort":"high"}));
                    if !first {
                        assert_eq!(body["messages"][1]["content"][0]["signature"], "sig");
                        assert_eq!(body["messages"][2]["content"][0]["tool_use_id"], "c1");
                    }
                } else {
                    assert_eq!(body["reasoning"], json!({"effort":"high"}));
                    if !first {
                        assert_eq!(body["input"][1]["encrypted_content"], "opaque");
                        assert_eq!(body["input"][3]["call_id"], "c1");
                    }
                }
            }
        };
        timeout(Duration::from_secs(5), async {
            tokio::join!(serve, roundtrip(adapter.as_ref(), &opts, None))
        })
        .await
        .unwrap();
    }
}
