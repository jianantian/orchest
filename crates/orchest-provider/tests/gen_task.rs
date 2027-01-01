#![cfg(feature = "gen")]

use orchest_protocol::{
    ErrorCode, GenAsset, GenAssetRole, GenHandle, GenRequest, GenStatus, Modality,
};
use orchest_provider::{gen, ProviderConfig, Registry};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
mod support;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

const MODEL: &str = "Private/Team-A/vNext:2";
const VIDEO: &str = "POST /old/contents/generations/tasks";
const QUERY: &str = "GET /old/contents/generations/tasks/job%2F9%3Fa";
const IMAGE: &str = "POST /old/images/generations";

fn request() -> GenRequest {
    GenRequest {
        prompt: "winter".into(),
        params: json!({"model": "must-not-override"}),
        music: None,
    }
}

fn url(url: &str, media: &str, role: GenAssetRole) -> GenAsset {
    GenAsset::Url {
        url: url.into(),
        media_type: Some(media.into()),
        role,
    }
}

// Each scripted response consumes exactly one request. A replay either hits
// a GET expectation or finds the listener closed.
async fn fixture(
    provider: &str,
    steps: Vec<(&'static str, Value)>,
) -> (ProviderConfig, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cfg = ProviderConfig::new(provider, MODEL)
        .with_api_key("old-key")
        .with_api_url(format!("http://{}/old/", listener.local_addr().unwrap()));
    let server = tokio::spawn(async move {
        for (expected, response) in steps {
            if let Some(body) = support::exchange(&listener, expected, "old-key", &response).await {
                assert_eq!(body["model"], MODEL);
            }
        }
    });
    (cfg, server)
}

async fn finish(server: JoinHandle<()>) {
    tokio::time::timeout(Duration::from_secs(3), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn synchronous_results_belong_to_the_submitting_instance() {
    for (provider, output, path, response, asset) in [
        (
            "volcengine",
            Modality::Image,
            IMAGE,
            json!({"data":[{"url":"https://a/x.png"}]}),
            url("https://a/x.png", "image/png", GenAssetRole::Primary),
        ),
        (
            "minimax",
            Modality::Audio,
            "POST /old/v1/music_generation",
            json!({"base_resp":{"status_code":0},"data":{"audio":"https://a/x.mp3"}}),
            url("https://a/x.mp3", "audio/mpeg", GenAssetRole::Primary),
        ),
    ] {
        let (cfg, server) = fixture(provider, vec![(path, response)]).await;
        let adapter = gen::build(&cfg, output, None).unwrap();
        let handle = adapter.submit(request()).await.unwrap();
        assert_eq!(handle.provider.as_deref(), Some(provider));
        assert!(!handle.id.is_empty());
        assert_eq!(adapter.poll(&handle).await.unwrap(), GenStatus::Done);
        let other = gen::build(&cfg, output, None).unwrap();
        assert!(other.fetch(&handle).await.is_err());
        assert_eq!(adapter.fetch(&handle).await.unwrap().assets, [asset]);
        assert!(adapter.fetch(&handle).await.is_err());
        finish(server).await;
    }
}

#[tokio::test]
async fn video_survives_a_default_change_and_recovery_only_queries_the_saved_job() {
    let done = json!({"status":"succeeded","content":{"video_url":"https://a/x.mp4","last_frame_url":"https://a/end.png"}});
    let (old, server) = fixture(
        "volcengine",
        vec![
            (VIDEO, json!({"id":"job/9?a"})),
            (QUERY, json!({"status":"running"})),
            (QUERY, done.clone()),
            (QUERY, done),
        ],
    )
    .await;
    let deployments = std::collections::HashMap::from([
        ("old", old),
        (
            "new",
            ProviderConfig::new("volcengine", "New/Model")
                .with_api_key("new-key")
                .with_api_url("http://127.0.0.1:1/new"),
        ),
    ]);
    let mut default = "old";
    let task = gen::build(&deployments[default], Modality::Video, None).unwrap();
    let handle = task.submit(request()).await.unwrap();
    assert_eq!(handle.id, "job/9?a");
    assert_eq!(handle.provider.as_deref(), Some("volcengine"));
    let saved = serde_json::to_string(&(default, &handle)).unwrap();
    assert!(!saved.contains("old-key"));
    default = "new";
    let new = gen::build(&deployments[default], Modality::Video, None).unwrap();
    assert_eq!(new.model_name(), "New/Model");
    assert_eq!(task.poll(&handle).await.unwrap(), GenStatus::Running);
    drop(task);
    let (deployment, handle): (String, GenHandle) = serde_json::from_str(&saved).unwrap();
    let resumed = gen::build(&deployments[deployment.as_str()], Modality::Video, None).unwrap();
    assert_eq!(resumed.poll(&handle).await.unwrap(), GenStatus::Done);
    assert_eq!(
        resumed.fetch(&handle).await.unwrap().assets,
        [
            url("https://a/x.mp4", "video/mp4", GenAssetRole::Primary),
            url("https://a/end.png", "image/png", GenAssetRole::Preview),
        ]
    );
    finish(server).await;
}

#[tokio::test]
async fn upstream_rejection_keeps_request_id_without_echoing_the_body() {
    for (provider, output, path) in [
        ("volcengine", Modality::Image, IMAGE),
        ("volcengine", Modality::Video, VIDEO),
        (
            "aliyun",
            Modality::Image,
            "POST /old/services/aigc/text2image/image-synthesis",
        ),
        (
            "crazyrouter",
            Modality::Image,
            "POST /old/v1/images/generations",
        ),
        ("renderful", Modality::Image, "POST /old/generations"),
        ("minimax", Modality::Audio, "POST /old/v1/music_generation"),
        ("mureka", Modality::Audio, "POST /old/v1/song/generate"),
        ("aliyun", Modality::Audio, "POST /old"),
        ("suno", Modality::Audio, "POST /old/api/v1/generate"),
    ] {
        let (cfg, server) = fixture(
            provider,
            vec![(
                path,
                json!({"request_id":"r42","error":"rejected winter https://private/?sig=secret"}),
            )],
        )
        .await;
        let task = gen::build(&cfg, output, None).unwrap();
        let error = task.submit(request()).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::ProviderHttpError);
        assert_eq!(error.status, Some(400));
        assert!(!error.message.contains("winter"));
        assert!(!error.message.contains("secret"));
        finish(server).await;
        assert_eq!(error.diagnostic_metadata["request_id"], "r42");
    }
}

#[tokio::test]
async fn synchronous_tasks_reject_unrelated_assets() {
    for (provider, output, path) in [
        ("volcengine", Modality::Image, IMAGE),
        ("minimax", Modality::Audio, "POST /old/v1/music_generation"),
    ] {
        let (cfg, server) = fixture(
            provider,
            vec![(path, json!({"content":{"video_url":"https://a/x.mp4"}}))],
        )
        .await;
        let task = gen::build(&cfg, output, None).unwrap();
        assert_eq!(
            task.submit(request()).await.unwrap_err().code,
            ErrorCode::InvalidResponse
        );
        finish(server).await;
    }
}

#[tokio::test]
async fn terminal_video_states_do_not_replay_submit() {
    for status in ["failed", "cancelled"] {
        let (cfg, server) = fixture(
            "volcengine",
            vec![
                (VIDEO, json!({"id":"job/9?a"})),
                (QUERY, json!({"status":status})),
            ],
        )
        .await;
        let task = gen::build(&cfg, Modality::Video, None).unwrap();
        let handle = task.submit(request()).await.unwrap();
        assert_eq!(task.poll(&handle).await.unwrap(), GenStatus::Failed);
        finish(server).await;
    }
}

#[tokio::test]
async fn video_requires_a_real_id_and_a_primary_video() {
    let (cfg, server) = fixture(
        "volcengine",
        vec![
            (VIDEO, json!({})),
            (VIDEO, json!({"id":"job/9?a"})),
            (
                QUERY,
                json!({"status":"succeeded","content":{"last_frame_url":"https://a/end.png"}}),
            ),
        ],
    )
    .await;
    let task = gen::build(&cfg, Modality::Video, None).unwrap();
    assert_eq!(
        task.submit(request()).await.unwrap_err().code,
        ErrorCode::InvalidResponse
    );
    let handle = task.submit(request()).await.unwrap();
    assert_eq!(
        task.fetch(&handle).await.unwrap_err().code,
        ErrorCode::InvalidResponse
    );
    finish(server).await;
}

#[tokio::test]
#[ignore = "run with --release --ignored --nocapture"]
async fn compare_generation_latency() {
    let step = (IMAGE, json!({"data":[{"url":"https://a/x.png"}]}));
    let (cfg, server) = fixture("volcengine", vec![step; 22]).await;
    let registry = Registry::with_builtin();
    let mut builds = [Vec::new(), Vec::new()];
    let mut submits = [Vec::new(), Vec::new()];
    for round in 0..11 {
        for side in [round % 2, 1 - round % 2] {
            let req = request();
            let start = Instant::now();
            let task = if side == 0 {
                registry
                    .gen()
                    .provider("volcengine")
                    .emits([Modality::Image])
                    .build(&cfg)
            } else {
                gen::build(&cfg, Modality::Image, None)
            }
            .unwrap();
            let build = start.elapsed();
            let start = Instant::now();
            let handle = task.submit(req).await.unwrap();
            let submit = start.elapsed();
            assert_eq!(
                task.fetch(&handle).await.unwrap().assets,
                [url("https://a/x.png", "image/png", GenAssetRole::Primary)]
            );
            if round == 0 {
                eprintln!("first side={side} build={build:?} submit={submit:?}");
            } else {
                builds[side].push(build);
                submits[side].push(submit);
            }
        }
    }
    finish(server).await;
    for (side, name) in ["registry", "explicit"].iter().enumerate() {
        for (phase, samples) in [
            ("build", &mut builds[side]),
            ("first submit", &mut submits[side]),
        ] {
            samples.sort_unstable();
            eprintln!(
                "{name} {phase} n=10 median={:?} range={:?}..{:?}",
                (samples[4] + samples[5]) / 2,
                samples[0],
                samples[9]
            );
        }
    }
}
