#![cfg(feature = "gen")]

use orchest_protocol::{GenAsset, GenAssetRole, GenRequest, GenStatus, Modality, MusicParams};
use orchest_provider::{gen, ProviderConfig};
use serde_json::{json, Value};
use std::time::Duration;
mod support;
use tokio::net::TcpListener;

const MODELS: [&str; 2] = ["Private/Team-A/vNext:2", "studio/Beta+Mix@3"];
const AUDIO: &str = "https://media.invalid/song.mp3";

struct Route {
    provider: &'static str,
    endpoint: &'static str,
    instrumental: bool,
    submit: &'static str,
    body: Value,
    response: Value,
    poll: Option<Poll>,
    lyrics: Option<(&'static str, Value, Value)>,
}

struct Poll {
    id: &'static str,
    path: &'static str,
    pending: Value,
    done: Value,
}

async fn exchange(listener: &TcpListener, expected: &str, body: Option<&Value>, reply: &Value) {
    let actual = support::exchange(listener, expected, "music-key", reply).await;
    assert_eq!(actual.as_ref(), body);
}

async fn check(route: Route, model: &str) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cfg = ProviderConfig::new(route.provider, model)
        .with_api_key("music-key")
        .with_api_url(format!(
            "http://{}{}",
            listener.local_addr().unwrap(),
            route.endpoint
        ));
    let server = async {
        exchange(&listener, route.submit, Some(&route.body), &route.response).await;
        if let Some(poll) = &route.poll {
            exchange(&listener, poll.path, None, &poll.pending).await;
            exchange(&listener, poll.path, None, &poll.done).await;
        }
        if let Some((path, body, response)) = &route.lyrics {
            exchange(&listener, path, Some(body), response).await;
        }
        drop(listener);
    };
    let client = async {
        let task = gen::build(&cfg, Modality::Audio, Some("music")).unwrap();
        assert_eq!(task.model_name(), model);
        let handle = task
            .submit(GenRequest {
                prompt: "sunrise".into(),
                params: json!({"model":"must-not-override"}),
                music: Some(MusicParams {
                    instrumental: Some(route.instrumental),
                    ..Default::default()
                }),
            })
            .await
            .unwrap();
        assert_eq!(handle.provider.as_deref(), Some(route.provider));
        assert!(!handle.id.is_empty());
        if let Some(poll) = &route.poll {
            assert_eq!(handle.id, poll.id);
            assert_eq!(task.poll(&handle).await.unwrap(), GenStatus::Pending);
        }
        assert_eq!(task.poll(&handle).await.unwrap(), GenStatus::Done);
        let result = task.fetch(&handle).await.unwrap();
        assert_eq!(
            result.assets,
            [GenAsset::Url {
                url: AUDIO.into(),
                media_type: Some("audio/mpeg".into()),
                role: GenAssetRole::Primary,
            }]
        );
        if route.lyrics.is_some() {
            assert_eq!(result.timed_text.unwrap().segments[0].text, "dawn");
        }
        assert!(task.fetch(&handle).await.is_err());
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(server, client)
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn mureka_polls_the_submitted_song_or_instrumental() {
    for (instrumental, submit, path) in [
        (
            false,
            "POST /studio/v1/song/generate",
            "GET /studio/v1/song/query/job%2F9%3Fa",
        ),
        (
            true,
            "POST /studio/v1/instrumental/generate",
            "GET /studio/v1/instrumental/query/job%2F9%3Fa",
        ),
    ] {
        for model in MODELS {
            let route = Route {
                provider: "mureka",
                endpoint: "/studio/",
                instrumental,
                submit,
                body: json!({"model":model,"prompt":"sunrise"}),
                response: json!({"id":"job/9?a"}),
                poll: Some(Poll {
                    id: "job/9?a",
                    path,
                    pending: json!({"status":"preparing"}),
                    done: json!({"status":"succeeded","choices":[{"url":AUDIO}]}),
                }),
                lyrics: None,
            };
            check(route, model).await;
        }
    }
}

#[tokio::test]
async fn aliyun_polls_and_fetches_the_inline_result() {
    for model in MODELS {
        let route = Route {
            provider: "aliyun",
            endpoint: "/studio/music",
            instrumental: true,
            submit: "POST /studio/music",
            body: json!({"model":model,"input":{"prompt":"sunrise","format":"mp3","is_instrumental":true,"gender":"female"}}),
            response: json!({"output":{"audio":{"url":AUDIO}}}),
            poll: None,
            lyrics: None,
        };
        check(route, model).await;
    }
}

#[tokio::test]
async fn suno_polls_and_fetches_lyrics_for_the_submitted_task() {
    for model in MODELS {
        let route = Route {
            provider: "suno",
            endpoint: "/studio/",
            instrumental: false,
            submit: "POST /studio/api/v1/generate",
            body: json!({"model":model,"prompt":"sunrise","customMode":false,"instrumental":false,"callBackUrl":"https://localhost/suno-callback"}),
            response: json!({"code":200,"data":{"taskId":"job+9&x"}}),
            poll: Some(Poll {
                id: "job+9&x",
                path: "GET /studio/api/v1/generate/record-info?taskId=job%2B9%26x",
                pending: json!({"code":200,"data":{"status":"PENDING"}}),
                done: json!({"code":200,"data":{"status":"SUCCESS","response":{"sunoData":[{"id":"track-1","audioUrl":AUDIO}]}}}),
            }),
            lyrics: Some((
                "POST /studio/api/v1/generate/get-timestamped-lyrics",
                json!({"taskId":"job+9&x","audioId":"track-1"}),
                json!({"code":200,"data":{"alignedWords":[{"word":"dawn","startS":1.0,"endS":2.0,"success":true}]}}),
            )),
        };
        check(route, model).await;
    }
}
