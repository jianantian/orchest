#![cfg(feature = "sqlite-session")]
mod approval_support;
use approval_support::*;
use orchest::{
    run::AgentRun,
    session::{approval::*, SessionError, SessionStore, SqliteSessionStore as Db},
};
use std::sync::{atomic::Ordering::SeqCst, Arc};
#[tokio::test]
async fn park_and_protect() {
    let d = tempfile::tempdir().unwrap();
    let db = Arc::new(Db::open(d.path().join("db")).unwrap());
    let host = Arc::new(FakeHost::default());
    let key = host.start(db.clone(), d.path()).await;
    let before = db.read("s", 1).await.unwrap();
    for input in [None, Some("new")] {
        let cfg = host.config(db.clone(), d.path());
        let result = match input {
            Some(s) => {
                AgentRun::resume_with_input(cfg, s.into(), host.clone(), host.registry()).await
            }
            None => AgentRun::resume(cfg, host.clone(), host.registry()).await,
        };
        assert!(matches!(result, Err(SessionError::ApprovalRequired)));
    }
    assert_eq!(before, db.read("s", 1).await.unwrap());
    assert_eq!(host.hook.load(SeqCst), 1);
    let r = decide(
        &*db,
        &Reply {
            key,
            action: Action::Approve,
            audit: "operator".into(),
        },
        clock,
    )
    .await
    .unwrap();
    assert_eq!(r.stage, Stage::Revalidate);
    assert!(host.calls.lock().unwrap().is_empty());
}
