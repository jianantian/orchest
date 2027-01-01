#![cfg(feature = "sqlite-session")]
use async_trait::async_trait;
use orchest::{
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, Role, StopReason, StreamEvent, TokenUsage,
    },
    run::{AgentConfig, AgentRun},
    session::{
        input::*,
        inspection::{InspectionError, SessionReader, Snapshot},
        SessionError, SessionEvent, SessionEventKind as K, SessionLog, SessionMeta, SessionStore,
        SqliteSessionStore as Db,
    },
    tool::{registry::ToolRegistry, ToolDef},
};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    Arc,
};
use tokio::sync::mpsc;

fn command(id: &str) -> Command {
    Command::Submit(Submission {
        id: id.into(),
        role: Role::User,
        mode: Mode::FollowUp,
        content: vec![ContentBlock::Text(id.into())],
    })
}
struct FakeStore {
    db: Db,
    point: String,
    armed: AtomicBool,
    confirmed: AtomicU64,
    flush_count: AtomicU64,
}
impl FakeStore {
    fn new(db: Db, point: &str) -> Self {
        Self {
            db,
            point: point.into(),
            armed: false.into(),
            confirmed: 2.into(),
            flush_count: 0.into(),
        }
    }
}
async fn stop_here() {
    tokio::fs::write(std::env::var("ORCHEST_TEST_MARKER").unwrap(), "ready")
        .await
        .unwrap();
    std::future::pending::<()>().await;
}
#[async_trait]
impl SessionStore for FakeStore {
    fn reliable_inputs(&self) -> bool {
        true
    }
    fn guarded_reader(&self) -> Option<&dyn SessionReader> {
        Some(&self.db)
    }
    async fn input_snapshot(&self, id: &str) -> Result<Snapshot, InspectionError> {
        let mut s = self.db.input_snapshot(id).await?;
        if self.point.starts_with("delay") {
            s.durable_seq = Some(self.confirmed.load(SeqCst))
        }
        Ok(s)
    }
    async fn acquire_writer(&self, id: &str) -> Result<Option<Arc<dyn Send + Sync>>, SessionError> {
        self.db.acquire_writer(id).await
    }
    async fn get_meta(&self, id: &str) -> Result<Option<SessionMeta>, SessionError> {
        self.db.get_meta(id).await
    }
    async fn put_meta(&self, m: &SessionMeta) -> Result<(), SessionError> {
        self.db.put_meta(m).await
    }
    async fn append(&self, id: &str, events: &[SessionEvent]) -> Result<(), SessionError> {
        self.db.append(id, events).await?;
        for e in events {
            match e.kind {
                K::InputV1 {
                    fact: Fact::Accepted { .. },
                } => match self.point.as_str() {
                    "append" => stop_here().await,
                    "conflict" => {
                        return Err(SessionError::SequenceConflict {
                            expected: e.seq + 1,
                            found: e.seq,
                        })
                    }
                    "ack" | "delay" => self.armed.store(true, SeqCst),
                    _ => (),
                },
                K::RunEnded { .. } if self.point.ends_with("terminal") => {
                    self.armed.store(true, SeqCst)
                }
                _ => (),
            }
        }
        Ok(())
    }
    async fn read(&self, id: &str, from: u64) -> Result<Vec<SessionEvent>, SessionError> {
        self.db.read(id, from).await
    }
    async fn flush(&self, id: &str) -> Result<(), SessionError> {
        self.flush_count.fetch_add(1, SeqCst);
        if self.armed.load(SeqCst) && self.point.starts_with("delay") {
            return Err(SessionError::Storage("delayed".into()));
        }
        self.db.flush(id).await?;
        if self.armed.load(SeqCst) {
            stop_here().await
        }
        self.confirmed
            .store(self.db.read(id, 1).await?.len() as u64, SeqCst);
        Ok(())
    }
    async fn delete(&self, id: &str) -> Result<(), SessionError> {
        self.db.delete(id).await
    }
    async fn list(&self) -> Result<Vec<String>, SessionError> {
        self.db.list().await
    }
}
#[derive(Default)]
struct FakeAdapter(AtomicU64);
#[async_trait]
impl ModelAdapter for FakeAdapter {
    fn provider_name(&self) -> &str {
        "mock"
    }
    fn model_name(&self) -> &str {
        "mock"
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    async fn complete(
        &self,
        messages: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        self.0.fetch_add(1, SeqCst);
        assert_eq!(
            messages
                .iter()
                .filter(|m| m.content == [ContentBlock::Text("one".into())])
                .count(),
            1
        );
        if std::env::var("ORCHEST_CRASH_POINT").as_deref() == Ok("model") {
            stop_here().await
        }
        Ok(ModelResponse {
            content: vec![ContentBlock::Text("done".into())],
            usage: TokenUsage::default(),
            stop_reason: StopReason::EndTurn,
            option_adjustments: vec![],
        })
    }
}
async fn resume(store: Arc<dyn SessionStore>) -> u64 {
    let cfg = AgentConfig::builder("agent", "mock/mock")
        .session_store(store, "s")
        .build()
        .unwrap();
    let model = Arc::new(FakeAdapter::default());
    let (h, _events) = AgentRun::resume(cfg, model.clone(), ToolRegistry::new())
        .await
        .unwrap();
    h.wait().await;
    model.0.load(SeqCst)
}
async fn seed(db: &Db) -> Address {
    let mut log = SessionLog::new();
    log.append(K::RunStarted {
        run_id: Default::default(),
        agent_name: "agent".into(),
    });
    log.append(K::RunEnded {
        output: serde_json::Value::Null,
        stop_reason: StopReason::EndTurn,
    });
    db.put_meta(&SessionMeta::new("s", "agent")).await.unwrap();
    db.append("s", log.events()).await.unwrap();
    request(db, "s", None, Command::Inspect)
        .await
        .unwrap()
        .address
}
#[tokio::test]
async fn crash_child() {
    let Ok(point) = std::env::var("ORCHEST_CRASH_POINT") else {
        return;
    };
    let store = Arc::new(FakeStore::new(
        Db::open(std::env::var("ORCHEST_TEST_DB").unwrap()).unwrap(),
        &point,
    ));
    let a = request(&*store, "s", None, Command::Inspect)
        .await
        .unwrap()
        .address;
    request(&*store, "s", Some(&a), command("one"))
        .await
        .unwrap();
    resume(store).await;
    panic!("fault not reached")
}
#[tokio::test]
async fn hard_exit() {
    for point in ["append", "ack", "model", "terminal"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let marker = dir.path().join("ready");
        let a = seed(&Db::open(&path).unwrap()).await;
        let mut child = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crash_child"])
            .env("ORCHEST_CRASH_POINT", point)
            .env("ORCHEST_TEST_DB", &path)
            .env("ORCHEST_TEST_MARKER", &marker)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !tokio::fs::try_exists(&marker).await.unwrap() {
                assert!(child.try_wait().unwrap().is_none(), "{point}");
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let observer = Db::open(&path).unwrap();
        assert_eq!(
            request(&observer, "s", Some(&a), command("one"))
                .await
                .unwrap_err(),
            InputError::Busy
        );
        drop(observer);
        child.kill().await.unwrap();
        let db = Arc::new(Db::open(&path).unwrap());
        let before = request(&*db, "s", Some(&a), Command::Query("one".into()))
            .await
            .unwrap();
        let retry = request(&*db, "s", Some(&a), command("one")).await.unwrap();
        assert_eq!(before.status, retry.status);
        assert_eq!(before.observed, retry.observed);
        let expected = match point {
            "model" => State::Included,
            "terminal" => State::Completed,
            _ => State::Accepted,
        };
        assert_eq!(retry.status.unwrap().state, expected);
        if expected != State::Completed {
            assert_eq!(resume(db.clone()).await, 1)
        }
        let events = db.read("s", 1).await.unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(
                    e.kind,
                    K::InputV1 {
                        fact: Fact::Included { .. }
                    }
                ))
                .count(),
            1
        );
        let replay = SessionLog::from_events(events).unwrap();
        assert_eq!(
            replay.projection().inputs.status("one").unwrap().state,
            State::Completed
        );
    }
}
#[tokio::test]
async fn uncertain_prefix_and_conflict() {
    for point in ["delay", "delay-terminal", "conflict"] {
        let d = tempfile::tempdir().unwrap();
        let store = Arc::new(FakeStore::new(
            Db::open(d.path().join("db")).unwrap(),
            point,
        ));
        let a = seed(&store.db).await;
        let got = request(&*store, "s", Some(&a), command("one"))
            .await
            .unwrap();
        if point == "conflict" {
            assert_eq!(got.status.unwrap().accepted, 3);
            assert_eq!(store.db.read("s", 1).await.unwrap().len(), 3);
            continue;
        }
        if point == "delay-terminal" {
            request(&*store, "s", Some(&a), command("two"))
                .await
                .unwrap();
            assert_eq!(resume(store.clone()).await, 1);
            assert!(!store
                .db
                .read("s", 1)
                .await
                .unwrap()
                .iter()
                .any(|e| matches!(&e.kind,K::InputV1{fact:Fact::Included{id,..}} if id=="two")));
        } else {
            assert!(got.pending)
        }
        let flushes = store.flush_count.load(SeqCst);
        for cmd in [Command::Query("one".into()), command("one")] {
            let r = request(&*store, "s", Some(&a), cmd).await.unwrap();
            assert!(r.pending && r.status.is_none());
        }
        assert_eq!(flushes, store.flush_count.load(SeqCst));
    }
}

#[tokio::test]
async fn discarded_unconfirmed_tail() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("db");
    let db = Db::open(&path).unwrap();
    let a = seed(&db).await;
    let store = FakeStore::new(db, "delay");
    assert!(
        request(&store, "s", Some(&a), command("one"))
            .await
            .unwrap()
            .pending
    );
    drop(store);
    // Simulate a weak backend discarding everything beyond the last durable prefix.
    let db_path = path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = rusqlite::Connection::open(db_path).unwrap();
        assert_eq!(
            conn.execute("DELETE FROM session_events WHERE seq>2", [])
                .unwrap(),
            1
        );
    })
    .await
    .unwrap();
    let db = Db::open(path).unwrap();
    assert_eq!(
        request(&db, "s", Some(&a), Command::Query("one".into()))
            .await
            .unwrap_err(),
        InputError::Missing
    );
    assert_eq!(
        request(&db, "s", Some(&a), command("one"))
            .await
            .unwrap()
            .status
            .unwrap()
            .accepted,
        3
    );
}
