use orchest::model::{
    ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
    RequestOptions, StopReason, StreamEvent, TokenUsage, ToolDef,
};
use orchest::run::{AgentConfig, AgentRun, RunId};
use orchest::session::{
    SessionEventKind as K, SessionLog, SessionMeta, SessionStore, SqliteSessionStore,
};
use orchest::tool::registry::ToolRegistry;
use std::{sync::Arc, time::Instant};
struct Fixture;
#[async_trait::async_trait]
impl ModelAdapter for Fixture {
    fn provider_name(&self) -> &str {
        "offline"
    }
    fn model_name(&self) -> &str {
        "test"
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        _: Option<tokio::sync::mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        Ok(ModelResponse {
            content: vec![ContentBlock::Text("answer".into())],
            usage: TokenUsage::default(),
            stop_reason: StopReason::EndTurn,
            option_adjustments: vec![],
        })
    }
}
#[tokio::test]
async fn sample() {
    for n in [10, 1000] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions");
        let db = Arc::new(SqliteSessionStore::open(&path).unwrap());
        let mut l = SessionLog::new();
        l.append(K::RunStarted {
            run_id: RunId::new(),
            agent_name: "a".into(),
        });
        for _ in 0..n {
            l.append(K::UserMessage {
                content: vec![ContentBlock::Text("hello".into())],
            });
        }
        for i in 0..12 {
            let id = i.to_string();
            db.put_meta(&SessionMeta::new(&id, "a")).await.unwrap();
            db.append(&id, l.events()).await.unwrap();
            let cfg = AgentConfig::builder("a", "test")
                .build()
                .unwrap()
                .with_session_store(db.clone(), &id);
            // begin inspection
            {
                let start = Instant::now();
                let reader = SqliteSessionStore::open_reader(path.clone()).await.unwrap();
                let report = orchest::session::inspection::inspect_session(&reader, &id)
                    .await
                    .unwrap();
                assert_eq!(report.observed_seq, n + 1);
                println!("inspect {n} {}", start.elapsed().as_micros());
            }
            // end inspection
            let start = Instant::now();
            let (h, mut rx) = AgentRun::resume(cfg, Arc::new(Fixture), ToolRegistry::new())
                .await
                .unwrap();
            let mut ok = false;
            while let Some(event) = rx.recv().await {
                ok |= matches!(event, orchest::events::RuntimeEvent::RunCompleted { .. });
            }
            h.wait().await;
            assert!(ok);
            println!("resume {n} {}", start.elapsed().as_micros());
        }
    }
}
