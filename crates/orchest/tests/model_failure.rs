//! A real isolated HTTP request through to the root outcome. No external API.
use orchest::{
    atomic::{complete, CompletionRequest},
    events::RuntimeEvent,
    run::{AgentConfig, AgentRun, BackoffStrategy, RetryPolicy, RunOutcome},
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

async fn request(listener: &TcpListener) -> tokio::net::TcpStream {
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
    reader.into_inner()
}

async fn reply(listener: &TcpListener, status: &str, body: &str) {
    let mut socket = request(listener).await;
    let response = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    socket.write_all(response.as_bytes()).await.unwrap();
}

#[tokio::test]
async fn isolated_retry_and_root_report_their_own_failure() {
    for api in [Api::Messages, Api::Responses] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let adapter = bind_explicit(api, &root, SECRET, "fixture").unwrap();
        let serve = async {
            reply(
                &listener,
                "429 Limited\r\nRetry-After: 0",
                r#"{"error":{"type":"rate_limit_error"}}"#,
            )
            .await;
            reply(&listener, "400 Bad", r#"{"error":{"type":"invalid_request_error","param":"temperature","message":"echo-test-secret"}}"#).await;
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

const LIMITED: &str = "429 Limited\r\nRetry-After: 0";
const BUSY: &str = "503 Unavailable";
const OK: &str = "200 OK\r\nContent-Type: text/event-stream";
const SUCCESS: &str = concat!(
    "event: response.output_text.delta\ndata: ",
    r#"{"type":"response.output_text.delta","delta":"ok"}"#,
    "\n\n",
    "event: response.completed\ndata: ",
    r#"{"type":"response.completed","response":{"output":[{"type":"message","content":[{"type":"output_text","text":"ok"}]}],"usage":{"input_tokens":7,"output_tokens":2}}}"#,
    "\n\n"
);

#[tokio::test]
async fn atomic_attempts_stop_at_success_permanent_failure_or_retry_limit() {
    let delay = Duration::from_millis(25);
    let policy = RetryPolicy {
        backoff: BackoffStrategy::Fixed(delay),
        ..RetryPolicy::recommended()
    };
    for (statuses, retry, expected) in [
        (&[OK][..], true, Ok("ok")),
        (&["400 Bad"], true, Err(400)),
        (&[LIMITED], false, Err(429)),
        (&[LIMITED; 4], true, Err(429)),
        (&[BUSY, OK], true, Ok("ok")),
        (&[BUSY; 4], true, Err(503)),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let adapter = bind_explicit(Api::Responses, &root, SECRET, "fixture").unwrap();
        let call = complete(
            adapter.as_ref(),
            CompletionRequest {
                system: None,
                user: "go".into(),
                options: Default::default(),
                retry_policy: retry.then_some(policy.clone()),
            },
        );
        let serve = async {
            for &status in statuses {
                reply(&listener, status, if status == OK { SUCCESS } else { "{}" }).await;
            }
        };
        let start = tokio::time::Instant::now();
        let (_, result) = timeout(Duration::from_secs(5), async { tokio::join!(serve, call) })
            .await
            .unwrap();
        assert_eq!(result.as_deref().map_err(|e| e.status.unwrap()), expected);
        if statuses[0] == BUSY {
            assert!(start.elapsed() >= delay * (statuses.len() as u32 - 1));
        }
    }
}

#[tokio::test]
async fn abort_during_slow_response_or_backoff_stops_local_attempts() {
    let delay = Duration::from_millis(100);
    for backoff in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let adapter = bind_explicit(Api::Responses, &root, SECRET, "fixture").unwrap();
        let cfg = AgentConfig::builder("host", "fixture")
            .retry_policy(RetryPolicy {
                backoff: BackoffStrategy::Fixed(delay),
                ..RetryPolicy::recommended()
            })
            .build()
            .unwrap();
        let (handle, mut stream) = AgentRun::start_with_messages(
            cfg,
            vec![],
            "go".into(),
            adapter.into(),
            ToolRegistry::new(),
        );
        timeout(Duration::from_secs(5), async {
            // Hold the unanswered connection open through the terminal outcome.
            let _pending = if backoff {
                reply(&listener, BUSY, "{}").await;
                None
            } else {
                let socket = request(&listener).await;
                tokio::time::sleep(Duration::from_millis(25)).await;
                handle.abort();
                Some(socket)
            };
            let mut retries = 0;
            while let Some(event) = stream.recv().await {
                if let RuntimeEvent::ModelRetry {
                    attempt,
                    next_delay,
                    ..
                } = event
                {
                    assert_eq!(attempt, 1);
                    assert_eq!(next_delay, delay);
                    retries += 1;
                    handle.abort();
                }
            }
            assert_eq!(retries, usize::from(backoff));
            assert!(matches!(
                handle.outcome().unwrap(),
                RunOutcome::Aborted { .. }
            ));
            assert!(timeout(delay * 2, listener.accept()).await.is_err());
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn host_deadline_drops_a_slow_atomic_call_without_retrying() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let adapter = bind_explicit(Api::Responses, &root, SECRET, "fixture").unwrap();
    let delay = Duration::from_millis(25);
    let call = complete(
        adapter.as_ref(),
        CompletionRequest {
            system: None,
            user: "go".into(),
            options: Default::default(),
            retry_policy: Some(RetryPolicy {
                backoff: BackoffStrategy::Fixed(delay),
                ..RetryPolicy::recommended()
            }),
        },
    );
    // Start the host's response deadline only after the fixture has the request.
    let _socket = timeout(Duration::from_secs(5), async {
        tokio::pin!(call);
        let socket = tokio::select! {
            socket = request(&listener) => socket,
            result = &mut call => panic!("unexpected completion {result:?}"),
        };
        assert!(timeout(delay, call).await.is_err());
        socket
    })
    .await
    .unwrap();
    assert!(timeout(delay * 2, listener.accept()).await.is_err());
}
