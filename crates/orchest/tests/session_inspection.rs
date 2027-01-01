#![cfg(feature = "sqlite-session")]
use orchest::run::RunId;
use orchest::session::{
    inspection::{inspect_session, InspectionError as E, SessionReader, Snapshot},
    SessionEventKind as K, SessionLog, SessionMeta, SessionStore, SqliteSessionStore as Db,
};
async fn seed(db: &Db) {
    let mut l = SessionLog::new();
    l.append(K::RunStarted {
        run_id: RunId::new(),
        agent_name: "agent".into(),
    });
    db.put_meta(&SessionMeta::new("s", "agent")).await.unwrap();
    db.append("s", l.events()).await.unwrap();
}
#[tokio::test]
async fn sqlite_identity_and_read_only_errors() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("sessions");
    let reader = || Db::open_reader(path.clone());
    assert!(matches!(reader().await, Err(E::StorageMissing)));
    assert!(!path.exists());
    let db = Db::open(&path).unwrap();
    let r = reader().await.unwrap();
    let caps = orchest::run::AgentConfig::builder("a", "m")
        .build()
        .unwrap()
        .with_session_store(std::sync::Arc::new(reader().await.unwrap()), "s")
        .capabilities();
    assert!(caps.session_inspection && !caps.resume && !caps.conditional_resume);
    assert_eq!(inspect_session(&r, "s").await, Err(E::SessionMissing));
    db.put_meta(&SessionMeta::new("s", "agent")).await.unwrap();
    assert_eq!(inspect_session(&r, "s").await, Err(E::EmptyLog));
    seed(&db).await;
    let bytes = std::fs::read(&path).unwrap();
    let a = inspect_session(&r, "s").await.unwrap();
    assert!(a.observation.is_some());
    assert_eq!(
        a,
        inspect_session(&reader().await.unwrap(), "s")
            .await
            .unwrap()
    );
    assert_eq!(bytes, std::fs::read(&path).unwrap());
    assert!(!d.path().join(".orchest-session-locks").exists());
    db.delete("s").await.unwrap();
    seed(&db).await;
    assert_ne!(
        a.observation,
        inspect_session(&r, "s").await.unwrap().observation
    );
    let c = rusqlite::Connection::open(&path).unwrap();
    for (sql, err) in [
        ("UPDATE session_events SET seq=2", E::CorruptLog),
        (
            "UPDATE session_meta SET schema_version='7'",
            E::UnsupportedSchema,
        ),
    ] {
        c.execute_batch(sql).unwrap();
        assert_eq!(inspect_session(&r, "s").await, Err(err));
    }
    #[cfg(unix)]
    {
        std::fs::rename(&path, d.path().join("old")).unwrap();
        let new = Db::open(&path).unwrap();
        seed(&new).await;
        assert_eq!(inspect_session(&r, "s").await, Err(E::ReadConflict));
    }
}
struct Prefix(u64);
#[async_trait::async_trait]
impl SessionReader for Prefix {
    async fn snapshot(&self, _: &str) -> Result<Snapshot, E> {
        let mut l = SessionLog::new();
        l.append(K::RunStarted {
            run_id: RunId::new(),
            agent_name: "a".into(),
        });
        for _ in 1..9 {
            l.append(K::UserMessage { content: vec![] });
        }
        Ok(Snapshot {
            meta: SessionMeta::new("s", "a"),
            events: l.events().to_vec(),
            durable_seq: Some(self.0),
            identity: None,
            attempts: vec![],
        })
    }
}
#[tokio::test]
async fn durable_prefix_is_independent() {
    let r = inspect_session(&Prefix(6), "s").await.unwrap();
    assert_eq!(
        (r.observed_seq, r.durable_seq, r.observation),
        (9, Some(6), None)
    );
    assert_eq!(
        inspect_session(&Prefix(10), "s").await,
        Err(E::ReadConflict)
    );
}

// The child owns the writer while the parent inspects the unchanged prefix.
#[tokio::test]
async fn child_writer() {
    let Some(path) = std::env::var_os("ORCHEST_TEST_WRITER_PATH") else {
        return;
    };
    let db = Db::open(path).unwrap();
    let _lease = db.acquire_writer("s").await.unwrap().unwrap();
    println!("writer acquired");
    let mut signal = String::new();
    std::io::stdin().read_line(&mut signal).unwrap();
}
#[tokio::test]
async fn inspection_coexists_with_exclusive_writer() {
    use std::io::BufRead;
    use std::process::{Command, Stdio};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.db");
    let db = Db::open(&path).unwrap();
    seed(&db).await;
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_writer", "--nocapture"])
        .env("ORCHEST_TEST_WRITER_PATH", &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let ready = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut lines = ready.lines();
    assert!(lines.any(|line| line.unwrap().contains("writer acquired")));
    let r = Db::open_reader(path).await.unwrap();
    assert!(inspect_session(&r, "s")
        .await
        .unwrap()
        .observation
        .is_some());
    assert!(matches!(
        db.acquire_writer("s").await,
        Err(orchest::session::SessionError::WriterConflict(_))
    ));
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    assert!(db.acquire_writer("s").await.unwrap().is_some());
}

#[tokio::test]
async fn sdk_legacy_prefix() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("legacy");
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/sdk-runtime-events.json")).unwrap();
    let c = rusqlite::Connection::open(&path).unwrap();
    for line in fixture["inspection_sql"].as_array().unwrap() {
        c.execute_batch(line.as_str().unwrap()).unwrap();
    }
    drop(c);
    let reader = Db::open_reader(path).await.unwrap();
    let r = inspect_session(&reader, "legacy").await.unwrap();
    assert!(!format!("{r:?}").contains("SECRET_MARKER"));
    assert!(r.observation.is_none());
    assert_eq!(r.terminal.unwrap().seq, 4);
    assert_eq!(r.usage.settled.unwrap().tokens_used, 9007199254740993);
    for (id, err) in [
        ("empty", E::EmptyLog),
        ("broken", E::CorruptLog),
        ("future", E::UnsupportedSchema),
        ("absent", E::SessionMissing),
    ] {
        assert_eq!(inspect_session(&reader, id).await, Err(err));
    }
}

#[tokio::test]
async fn same_name_and_length_cannot_reuse_a_sqlite_observation() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("db");
    let db = Db::open(&path).unwrap();
    seed(&db).await;
    let a = inspect_session(&db, "s").await.unwrap();
    let other_path = d.path().join("copy");
    std::fs::copy(&path, &other_path).unwrap();
    let other = Db::open_reader(other_path).await.unwrap();
    let b = inspect_session(&other, "s").await.unwrap();
    assert_ne!(
        a.observation.as_ref().unwrap().scope,
        b.observation.unwrap().scope
    );
    db.put_meta(&SessionMeta::new("s", "agent")).await.unwrap();
    assert_eq!(
        inspect_session(&db, "s").await.unwrap().observation,
        a.observation
    );
    db.delete("s").await.unwrap();
    seed(&db).await;
    let c = inspect_session(&db, "s").await.unwrap();
    assert_eq!(a.observed_seq, c.observed_seq);
    assert_ne!(
        a.observation.unwrap().instance,
        c.observation.unwrap().instance
    );
}

#[tokio::test]
async fn signed_sqlite_positions_never_wrap_to_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions");
    let store = Db::open(&path).unwrap();
    seed(&store).await;
    assert!(store.read("s", u64::MAX).await.unwrap().is_empty());
    assert!(store.read_event("s", u64::MAX).await.unwrap().is_none());

    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute("UPDATE session_events SET seq = -1", [])
        .unwrap();
    assert_eq!(inspect_session(&store, "s").await, Err(E::CorruptLog));
    assert!(store.append("s", &[]).await.is_err());

    sql.execute("UPDATE session_events SET seq = ?1", [i64::MAX])
        .unwrap();
    let mut next = store.read("s", 1).await.unwrap();
    next[0].seq = i64::MAX as u64 + 1;
    assert!(store.append("s", &next).await.is_err());
    assert_eq!(store.read("s", 0).await.unwrap().len(), 1);
}
