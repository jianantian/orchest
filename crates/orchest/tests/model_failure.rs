//! A real isolated HTTP request through to the root outcome. No external API.
use orchest::{
    events::RuntimeEvent,
    run::{AgentConfig, AgentRun, RetryPolicy, RunOutcome},
    tool::registry::ToolRegistry,
};
use orchest_provider::routing::{bind_explicit, Api};
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::{timeout, Duration},
};

const SECRET: &str = "echo-test-secret";

async fn reject(listener: &TcpListener, status: &str, body: &str) {
    let (socket, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert_ne!(reader.read_line(&mut headers).await.unwrap(), 0);
    }
    let len = headers
        .lines()
        .find_map(|l| l.strip_prefix("content-length: "))
        .unwrap()
        .parse()
        .unwrap();
    reader.read_exact(&mut vec![0; len]).await.unwrap();
    let response = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    reader
        .get_mut()
        .write_all(response.as_bytes())
        .await
        .unwrap();
}

#[tokio::test]
async fn isolated_retry_and_root_report_their_own_failure() {
    for api in [Api::Messages, Api::Responses] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let adapter = bind_explicit(api, &root, SECRET, "fixture").unwrap();
        let serve = async {
            reject(
                &listener,
                "429 Limited\r\nRetry-After: 0",
                r#"{"error":{"type":"rate_limit_error"}}"#,
            )
            .await;
            reject(&listener, "400 Bad", r#"{"error":{"type":"invalid_request_error","param":"temperature","message":"echo-test-secret"}}"#).await;
        };
        let run = async {
            let mut cfg = AgentConfig::builder("host", "fixture").build().unwrap();
            cfg.retry_policy = Some(RetryPolicy::recommended());
            let (handle, mut stream) = AgentRun::start_with_messages(
                cfg,
                vec![],
                "go".into(),
                adapter.into(),
                ToolRegistry::new(),
            );
            let mut seen = Vec::new();
            while let Some(event) = stream.recv().await {
                let wire = serde_json::to_string(&event).unwrap();
                assert!(!wire.contains(SECRET) && !wire.contains(&root));
                match event {
                    RuntimeEvent::ModelRetry { diagnostic, .. }
                    | RuntimeEvent::RunFailed { diagnostic, .. } => {
                        seen.push(serde_json::to_value(diagnostic).unwrap())
                    }
                    _ => {}
                }
            }
            let outcome = handle.outcome().unwrap();
            assert!(!format!("{outcome:?}").contains(SECRET));
            let RunOutcome::Failed { diagnostic, .. } = outcome else {
                panic!("expected rejection")
            };
            let expected = json!({"source":"model","stage":"http","status":400,"category":"invalid_request_error","parameter":"temperature","retry_after_secs":null});
            assert_eq!(
                seen,
                [
                    json!({"source":"model","stage":"http","status":429,"category":"rate_limit_error","parameter":null,"retry_after_secs":0}),
                    expected.clone()
                ]
            );
            assert_eq!(serde_json::to_value(diagnostic).unwrap(), expected);
        };
        timeout(Duration::from_secs(5), async { tokio::join!(serve, run) })
            .await
            .unwrap();
    }
}
