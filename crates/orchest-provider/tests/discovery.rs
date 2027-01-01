#![cfg(feature = "http")]

use orchest_protocol::{ErrorCode, ProtocolError};
use orchest_provider::discovery::{ModelDiscovery, ModelPage};
use orchest_provider::find_model;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::time::timeout;

async fn listener() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").await.unwrap()
}

fn endpoint(server: &TcpListener) -> String {
    format!("http://{}/v1/models", server.local_addr().unwrap())
}

fn client(server: &TcpListener, provider: &str, key: &str) -> ModelDiscovery {
    ModelDiscovery::new(provider, key)
        .unwrap()
        .with_endpoint(&endpoint(server))
        .unwrap()
}

async fn page(
    server: &TcpListener,
    client: &mut ModelDiscovery,
    path: &str,
    auth: &str,
    (status, body): (&str, &str),
) -> Result<ModelPage, ProtocolError> {
    let reply = async {
        let (socket, _) = server.accept().await.unwrap();
        let mut socket = BufReader::new(socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(socket.read_line(&mut headers).await.unwrap(), 0);
        }
        assert_eq!(
            headers.lines().next().unwrap(),
            format!("GET {path} HTTP/1.1")
        );
        assert!(headers.lines().any(|line| line.eq_ignore_ascii_case(auth)));
        if auth.starts_with("x-api-key") {
            assert!(headers
                .lines()
                .any(|line| line.eq_ignore_ascii_case("anthropic-version: 2023-06-01")));
        }
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nLocation: /other\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len(),
        );
        socket
            .get_mut()
            .write_all(response.as_bytes())
            .await
            .unwrap();
    };
    let start = Instant::now();
    let (_, result) = timeout(Duration::from_secs(5), async {
        tokio::join!(reply, client.next_page())
    })
    .await
    .expect("expected exactly one GET");
    eprintln!("{path} {status} requests=1 elapsed={:?}", start.elapsed());
    result.map(|p| p.expect("expected a page"))
}

async fn finished(server: &TcpListener, client: &mut ModelDiscovery) {
    assert!(timeout(Duration::from_secs(1), client.next_page())
        .await
        .unwrap()
        .unwrap()
        .is_none());
    assert!(timeout(Duration::from_millis(25), server.accept())
        .await
        .is_err());
}

const PATH: &str = "/v1/models";
const KEY: &str = "x-api-key: fixture";
const BEARER: &str = "authorization: Bearer fixture";

#[tokio::test]
async fn openai_results_are_owned_and_account_scoped() {
    let server = listener().await;
    let mut first = client(&server, "openai", "fixture");
    let mut second = client(&server, "openai", "other");
    assert!(!format!("{first:?}").contains("fixture"));
    let a = page(
        &server,
        &mut first,
        PATH,
        BEARER,
        (
            "200 OK",
            r#"{"data":[{"id":"z/Private:1","owned_by":"org"},{"id":"a"}]}"#,
        ),
    )
    .await
    .unwrap();
    let b = page(
        &server,
        &mut second,
        PATH,
        "authorization: Bearer other",
        ("200 OK", r#"{"data":[]}"#),
    )
    .await
    .unwrap();
    finished(&server, &mut first).await;
    finished(&server, &mut second).await;
    assert_eq!(
        first
            .with_endpoint("https://other.invalid/models")
            .unwrap_err()
            .code,
        ErrorCode::InvalidRequest
    );
    assert_eq!(a.provider, "openai");
    assert_eq!(a.endpoint, endpoint(&server));
    assert_eq!(a.models.len(), 2);
    assert_eq!(a.models[0].id, "z/Private:1");
    assert_eq!(a.models[0].owned_by.as_deref(), Some("org"));
    assert_eq!(a.models[1].id, "a");
    assert!(a.models[1].owned_by.is_none());
    assert!(b.models.is_empty());
    assert!(find_model("openai/z/Private:1").is_none());
}

#[tokio::test]
async fn anthropic_cursors_cross_empty_pages_without_merging_catalog_facts() {
    let server = listener().await;
    let mut models = client(&server, "anthropic", "fixture");
    let first = page(
        &server,
        &mut models,
        PATH,
        KEY,
        (
            "200 OK",
            r#"{"data":[],"has_more":true,"last_id":"a/b+?&"}"#,
        ),
    )
    .await
    .unwrap();
    assert!(first.models.is_empty());
    let catalog_id = "anthropic/claude-sonnet-4-6";
    let original = find_model(catalog_id).unwrap().display_name;
    let body = r#"{
        "data": [
            {"id":"claude-sonnet-4-6","display_name":"Deployment","max_input_tokens":123,
             "max_tokens":42,"capabilities":{"future":{"supported":false}}},
            {"id":"unknown","max_tokens":null,"capabilities":null}
        ],
        "has_more":false
    }"#;
    let last = page(
        &server,
        &mut models,
        "/v1/models?after_id=a%2Fb%2B%3F%26",
        KEY,
        ("200 OK", body),
    )
    .await
    .unwrap();
    assert_eq!(last.provider, "anthropic");
    let m = &last.models[0];
    assert_eq!(m.display_name.as_deref(), Some("Deployment"));
    assert_eq!(m.max_input_tokens, Some(123));
    assert_eq!(m.max_tokens, Some(42));
    assert_eq!(
        m.capabilities.as_ref().unwrap()["future"]["supported"],
        false
    );
    assert!(last.models[1].max_tokens.is_none());
    assert!(last.models[1].capabilities.is_none());
    assert_ne!(original, "Deployment");
    assert_eq!(find_model(catalog_id).unwrap().display_name, original);
    finished(&server, &mut models).await;
}

#[tokio::test]
async fn positional_arrays_are_not_model_lists_or_records() {
    for (provider, auth, invalid) in [
        ("openai", BEARER, "[[]]"),
        (
            "anthropic",
            KEY,
            r#"[[{"id":"untrusted"}],true,"cursor-1"]"#,
        ),
    ] {
        let server = listener().await;
        let mut models = client(&server, provider, "fixture");
        for body in [
            invalid,
            r#"{"data":[["id",null,null,null,null,null]],"has_more":false}"#,
        ] {
            let error = page(&server, &mut models, PATH, auth, ("200 OK", body))
                .await
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::InvalidResponse);
        }
        let valid = r#"{"data":[{"id":"ok"}],"has_more":false}"#;
        let retry = page(&server, &mut models, PATH, auth, ("200 OK", valid))
            .await
            .unwrap();
        assert_eq!(retry.models[0].id, "ok");
    }
}

#[tokio::test]
async fn rejects_invalid_pages_without_advancing_or_following_redirects() {
    let server = listener().await;
    let mut models = client(&server, "anthropic", "fixture");
    for body in [
        r#"{"has_more":false}"#,
        r#"{"data":[{}],"has_more":false}"#,
        r#"{"data":[{"id":" "}],"has_more":false}"#,
        r#"{"data":[],"has_more":true}"#,
        r#"{"data":[]}"#,
    ] {
        let error = page(&server, &mut models, PATH, KEY, ("200 OK", body))
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidResponse);
    }
    for (status, code, expected) in [
        ("401 Unauthorized", 401, ErrorCode::InvalidApiKey),
        ("403 Forbidden", 403, ErrorCode::InvalidApiKey),
        ("302 Found", 302, ErrorCode::ProviderHttpError),
        ("500 Server Error", 500, ErrorCode::ProviderHttpError),
    ] {
        let err = page(&server, &mut models, PATH, KEY, (status, "sensitive"))
            .await
            .unwrap_err();
        assert_eq!(err.status, Some(code));
        assert_eq!(err.code, expected);
        assert_eq!(err.provider.as_deref(), Some("anthropic"));
        assert!(!format!("{err:?}").contains("sensitive"));
        assert!(!format!("{err:?}").contains("fixture"));
    }
    let a = r#"{"data":[],"has_more":true,"last_id":"a"}"#;
    let b = r#"{"data":[],"has_more":true,"last_id":"b"}"#;
    page(&server, &mut models, PATH, KEY, ("200 OK", a))
        .await
        .unwrap();
    page(
        &server,
        &mut models,
        "/v1/models?after_id=a",
        KEY,
        ("200 OK", b),
    )
    .await
    .unwrap();
    let err = page(
        &server,
        &mut models,
        "/v1/models?after_id=b",
        KEY,
        ("200 OK", a),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidResponse);
}

#[test]
fn rejects_invalid_scope_before_network_io() {
    let err = ModelDiscovery::new("unsupported", "key").err().unwrap();
    assert_eq!(err.code, ErrorCode::UnsupportedOperation);
    assert_eq!(
        ModelDiscovery::new("openai", " ").err().unwrap().code,
        ErrorCode::MissingApiKey
    );
    for url in [
        "invalid",
        "https://user:secret@host/v1/models",
        "https://host/?token=secret",
        "https://host/#secret",
    ] {
        let error = ModelDiscovery::new("openai", "key")
            .unwrap()
            .with_endpoint(url)
            .err()
            .unwrap();
        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(!format!("{error:?}").contains("secret"));
    }
}

#[tokio::test]
async fn deepseek_preserves_reported_metadata_and_isolates_credentials() {
    let server = listener().await;
    let make = |key| {
        ModelDiscovery::new("deepseek", key)
            .unwrap()
            .with_endpoint(&format!("http://{}/models", server.local_addr().unwrap()))
            .unwrap()
    };
    let mut first = make("fixture");
    let mut second = make("second-secret");
    let body = r#"{"data":[{"id":"new/flash","display_name":"New","context_window":4096,"max_output_tokens":512,"input_modalities":["text","other"],"output_modalities":["text"],"effort":{"supported_levels":["future"]},"api_capabilities":{"chat":{"new":true}}},{"id":"sparse"}]}"#;
    let result = page(&server, &mut first, "/models", BEARER, ("200 OK", body))
        .await
        .unwrap();
    assert_eq!(result.provider, "deepseek");
    let m = &result.models[0];
    assert_eq!(m.id, "new/flash");
    assert_eq!(m.display_name.as_deref(), Some("New"));
    assert_eq!(
        (m.context_window, m.max_output_tokens),
        (Some(4096), Some(512))
    );
    assert_eq!(m.input_modalities.as_ref().unwrap()[1], "other");
    assert_eq!(m.output_modalities.as_ref().unwrap()[0], "text");
    assert_eq!(m.effort.as_ref().unwrap()["supported_levels"][0], "future");
    assert_eq!(m.api_capabilities.as_ref().unwrap()["chat"]["new"], true);
    assert!(result.models[1].effort.is_none());
    finished(&server, &mut first).await;
    let auth = "authorization: Bearer second-secret";
    let err = page(
        &server,
        &mut second,
        "/models",
        auth,
        ("401 Unauthorized", "second-secret"),
    )
    .await
    .unwrap_err();
    assert!(!format!("{err:?} {second:?}").contains("second-secret"));
    let mut empty = make("fixture");
    assert!(page(
        &server,
        &mut empty,
        "/models",
        BEARER,
        ("200 OK", r#"{"data":[]}"#)
    )
    .await
    .unwrap()
    .models
    .is_empty());
    let mut slow = make("fixture").with_timeout(Duration::from_millis(50));
    assert_eq!(slow.next_page().await.unwrap_err().code, ErrorCode::Timeout);
}

#[tokio::test]
async fn go_discovery_retains_gateway_facts() {
    let server = listener().await;
    let path = "/inference/go/v1/models";
    let mut go = ModelDiscovery::new("opencode-go", "fixture")
        .unwrap()
        .with_endpoint(&format!("http://{}{path}", server.local_addr().unwrap()))
        .unwrap();
    let body = r#"{"data":[{"id":"foo/bar","type":"chat","limit":{"context":8192},"modalities":{"input":["text"]},"capabilities":{"tools":{"supported":true},"reasoning":{"effort":["low"]}}}]}"#;
    let result = page(&server, &mut go, path, BEARER, ("200 OK", body))
        .await
        .unwrap();
    assert_eq!(result.provider, "opencode-go");
    let m = &result.models[0];
    assert_eq!(m.model_type.as_deref(), Some("chat"));
    assert_eq!(m.limit.as_ref().unwrap()["context"], 8192);
    assert_eq!(m.modalities.as_ref().unwrap()["input"][0], "text");
    let caps = m.capabilities.as_ref().unwrap();
    assert_eq!(caps["tools"]["supported"], true);
    assert_eq!(caps["reasoning"]["effort"][0], "low");
    let config = orchest_provider::ProviderRuntimeConfig {
        model: "opencode-go/chat/foo/bar".into(),
        api_url: None,
        api_key: None,
        api_key_env: None,
        max_tokens: None,
    };
    let mut opts = orchest_protocol::RequestOptions {
        thinking: orchest_protocol::ThinkingLevel::Low,
        ..Default::default()
    };
    let check = || orchest_provider::reasoning::preflight(&config, Some(&result), &opts).unwrap();
    assert!(check().exact());
    opts.thinking = orchest_protocol::ThinkingLevel::High;
    assert!(
        !orchest_provider::reasoning::preflight(&config, Some(&result), &opts)
            .unwrap()
            .exact()
    );
}
