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
