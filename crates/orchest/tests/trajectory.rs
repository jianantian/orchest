//! Same SDK output for a durable session, an in-memory run and an atomic call.
#![cfg(feature = "atif")]

use async_trait::async_trait;
use orchest::{
    atomic::{complete, CompletionRequest},
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, Role, StopReason, StreamEvent, ToolDef,
    },
    run::{AgentConfig, AgentRun},
    session::{
        inspection::inspect_session, results::ResultReadError, Address, InMemorySessionStore,
        SessionStore,
    },
    tool::registry::ToolRegistry,
    trajectory::{ArchiveStatus, CompletionDisclosure, Disclosure, Trajectory, TrajectoryError},
};
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::mpsc;

struct Model;
#[async_trait]
impl ModelAdapter for Model {
    fn provider_name(&self) -> &str {
        "fixture"
    }
    fn model_name(&self) -> &str {
        "fixture"
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        Ok(ModelResponse {
            content: vec![ContentBlock::Text("answer\n第二行".into())],
            usage: Default::default(),
            stop_reason: StopReason::EndTurn,
            option_adjustments: vec![],
        })
    }
}

fn rows(doc: &Trajectory) -> Vec<Value> {
    let rows: Vec<Value> = doc
        .as_jsonl()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows[0]["meta"]["schema_version"], "ATIF-v2.0");
    assert_eq!(rows[1]["trajectory"]["step_count"], rows.len() - 2);
    assert!(rows[1..].iter().all(|r| r["trajectory_id"] == doc.id()));
    assert!(!doc.as_jsonl().contains("secret"));
    if let Some(folder) = std::env::var_os("ORCHEST_ATIF_TEST_DOCS") {
        std::fs::write(
            std::path::Path::new(&folder).join(format!("{}.atif.jsonl", doc.id())),
            doc.as_jsonl(),
        )
        .unwrap();
    }
    rows
}

fn request() -> CompletionRequest {
    CompletionRequest {
        system: Some("secret-system".into()),
        user: "secret-user".into(),
        options: Default::default(),
        retry_policy: None,
    }
}

#[tokio::test]
async fn atomic_calls_never_invent_an_agent_answer_or_usage() {
    let req = request();
    let result = complete(&Model, req.clone()).await;
    let hidden = Trajectory::completion("hidden", &req, &result, &Default::default()).unwrap();
    assert_eq!(rows(&hidden).len(), 5);
    assert!(!hidden.as_jsonl().contains("answer"));
    let mut allow = CompletionDisclosure::default();
    allow.response = true;
    let visible = Trajectory::completion("visible", &req, &result, &allow).unwrap();
    assert_eq!(
        rows(&visible)[4]["step"]["content"][0]["text"],
        "answer\n第二行"
    );
    let err = Err(ModelError::internal("secret-error", "secret-code"));
    let failed = Trajectory::completion("failed", &req, &err, &allow).unwrap();
    assert_eq!(rows(&failed).len(), 4);
    assert_eq!(
        rows(&failed)[1]["trajectory"]["extensions"]["org.orchest.atomic"]["outcome"],
        "failed"
    );
    assert!(!failed.as_jsonl().contains("org.orchest.session"));
    for key in ["metrics", "through", "retry_count", "cost"] {
        assert!(!failed.as_jsonl().contains(key));
    }
    assert!(matches!(
        Trajectory::completion("../unsafe", &req, &result, &allow),
        Err(TrajectoryError::InvalidId)
    ));
}

#[tokio::test]
async fn imported_history_and_in_memory_observations_are_not_durable() {
    let store = Arc::new(InMemorySessionStore::new());
    let config = AgentConfig::builder("secret-name", "fixture")
        .build()
        .unwrap()
        .with_session_store(store.clone(), "secret-id");
    let history = vec![
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text("secret-history".into())],
        },
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::Text("secret-previous".into())],
        },
    ];
    let (handle, mut events) = AgentRun::start_with_messages(
        config,
        history,
        "secret-current".into(),
        Arc::new(Model),
        ToolRegistry::new(),
    );
    while events.recv().await.is_some() {}
    handle.wait().await;
    let mut observation = inspect_session(&*store, "secret-id")
        .await
        .unwrap()
        .observation
        .unwrap();
    let allow = Disclosure::default();
    let doc = Trajectory::observed("chat", &*store, &observation, &allow)
        .await
        .unwrap();
    let r = rows(&doc);
    assert_eq!(
        r[1]["trajectory"]["extensions"]["org.orchest.session"]["basis"],
        "observed"
    );
    let sources: Vec<_> = r[2..]
        .iter()
        .map(|s| s["step"]["source"].as_str().unwrap())
        .collect();
    assert_eq!(sources, ["system", "user", "agent", "user", "agent"]);
    let meta = |index: usize| &r[index]["step"]["extensions"]["org.orchest.session"];
    assert_eq!(meta(4).get("step_start"), Some(&Value::Null));
    assert!(meta(6)["step_start"].is_u64());
    let address = Address {
        session_id: observation.session_id.clone(),
        scope: observation.scope.clone(),
        instance: observation.instance,
    };
    assert!(matches!(
        Trajectory::committed("chat", &*store, &address, observation.seq, &allow).await,
        Err(TrajectoryError::Source(ResultReadError::Unconfirmed))
    ));
    observation.seq += 1;
    assert!(Trajectory::observed("chat", &*store, &observation, &allow)
        .await
        .is_err());
    store.delete("secret-id").await.unwrap();
    assert!(Trajectory::observed("chat", &*store, &observation, &allow)
        .await
        .is_err());
}

#[tokio::test]
async fn concurrent_archive_is_idempotent_and_refuses_conflicts() {
    let folder = tempfile::tempdir().unwrap();
    let req = request();
    let doc =
        Trajectory::completion("entry", &req, &Ok("private".into()), &Default::default()).unwrap();
    assert!(doc.archive(folder.path().join("missing")).await.is_err());
    let (a, b) = tokio::join!(doc.archive(folder.path()), doc.archive(folder.path()));
    assert!(matches!(
        (a.unwrap(), b.unwrap()),
        (ArchiveStatus::Created, ArchiveStatus::Unchanged)
            | (ArchiveStatus::Unchanged, ArchiveStatus::Created)
    ));
    let other = Trajectory::completion(
        "entry",
        &req,
        &Err(ModelError::internal("fail", "failure")),
        &Default::default(),
    )
    .unwrap();
    assert!(matches!(
        other.archive(folder.path()).await,
        Err(TrajectoryError::Conflict)
    ));
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    assert_eq!(
        std::fs::read_to_string(folder.path().join("entry.atif.jsonl")).unwrap(),
        doc.as_jsonl()
    );
}
