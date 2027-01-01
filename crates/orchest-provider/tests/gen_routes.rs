#![cfg(feature = "gen")]

use orchest_protocol::{
    ErrorCode, GenAsset, GenAssetRole, GenRequest, GenResult, GenStatus, Modality, ProtocolError,
};
use orchest_provider::{gen, ProviderConfig};
use serde_json::{json, Value};
use std::time::Duration;
mod support;
use tokio::net::TcpListener;
use tokio::time::timeout;

const IMAGE: &str = "https://assets.invalid/winter.png";
const MODELS: [&str; 2] = ["Private/A/vNext:7", "Private/B/vNext:7"];

struct Route {
    provider: &'static str,
    submit: &'static str,
    body: Value,
    response: Value,
    poll: Option<Poll>,
}

struct Poll {
    path: &'static str,
    running: Value,
    done: Value,
    fetch: Value,
}

fn routes() -> Vec<Route> {
    let wanx = json!({"output":{"task_status":"SUCCEEDED","results":[{"url":IMAGE}]}});
    let render = json!({"status":"completed","outputs":[IMAGE]});
    vec![
        Route {
            provider: "aliyun",
            submit: "/deployment/services/aigc/text2image/image-synthesis",
            body: json!({"input":{"prompt":"winter"},"parameters":{"size":"1024*1024"}}),
            response: json!({"output":{"task_id":"job/9?a"}}),
            poll: Some(Poll {
                path: "/deployment/tasks/job%2F9%3Fa",
                running: json!({"output":{"task_status":"RUNNING"}}),
                done: wanx.clone(),
                fetch: wanx,
            }),
        },
        Route {
            provider: "renderful",
            submit: "/deployment/generations",
            body: json!({"prompt":"winter","type":"text-to-image"}),
            response: json!({"id":"job/9?a"}),
            poll: Some(Poll {
                path: "/deployment/generations/job%2F9%3Fa",
                running: json!({"status":"processing"}),
                done: render.clone(),
                fetch: render,
            }),
        },
        Route {
            provider: "crazyrouter",
            submit: "/deployment/v1/images/generations",
            body: json!({"prompt":"winter","n":1,"size":"1024x1024"}),
            response: json!({"data":[{"url":IMAGE}]}),
            poll: None,
        },
    ]
}

async fn run(route: &Route, model: &str) -> Result<GenResult, ProtocolError> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cfg = ProviderConfig::new(route.provider, model)
        .with_api_key("loopback")
        .with_api_url(format!(
            "http://{}/deployment/",
            listener.local_addr().unwrap()
        ));
    let server = async move {
        let mut expected = route.body.clone();
        expected["model"] = json!(model);
        let body = support::exchange(
            &listener,
            &format!("POST {}", route.submit),
            "loopback",
            &route.response,
        )
        .await;
        assert_eq!(body, Some(expected));
        if let Some(poll) = &route.poll {
            for response in [&poll.running, &poll.done, &poll.fetch] {
                support::exchange(
                    &listener,
                    &format!("GET {}", poll.path),
                    "loopback",
                    response,
                )
                .await;
            }
        }
    };
    let client = async {
        let task = gen::build(&cfg, Modality::Image, Some("image")).unwrap();
        assert_eq!(task.model_name(), model);
        let handle = task
            .submit(GenRequest {
                prompt: "winter".into(),
                params: json!({}),
                music: None,
            })
            .await?;
        assert_eq!(handle.provider.as_deref(), Some(route.provider));
        if route.poll.is_some() {
            assert_eq!(handle.id, "job/9?a");
            assert_eq!(task.poll(&handle).await.unwrap(), GenStatus::Running);
        } else {
            assert!(!handle.id.is_empty());
        }
        assert_eq!(task.poll(&handle).await.unwrap(), GenStatus::Done);
        task.fetch(&handle).await
    };
    let ((), result) = timeout(Duration::from_secs(5), async {
        tokio::join!(server, client)
    })
    .await
    .unwrap();
    result
}

#[tokio::test]
async fn generation_preserves_opaque_models_and_returns_primary_assets() {
    for route in routes() {
        for model in MODELS {
            assert_eq!(
                run(&route, model).await.unwrap().assets,
                [GenAsset::Url {
                    url: IMAGE.into(),
                    media_type: Some("image/png".into()),
                    role: GenAssetRole::Primary
                }],
                "{} {model}",
                route.provider
            );
        }
    }
}

#[tokio::test]
async fn image_routes_reject_missing_jobs_and_empty_results() {
    for mut route in routes() {
        if let Some(poll) = &mut route.poll {
            poll.fetch = json!({});
            assert_eq!(
                run(&route, MODELS[0]).await.unwrap_err().code,
                ErrorCode::InvalidResponse
            );
        }
        route.response = json!({});
        route.poll = None;
        assert_eq!(
            run(&route, MODELS[0]).await.unwrap_err().code,
            ErrorCode::InvalidResponse
        );
    }
}
