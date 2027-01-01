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
#[tokio::test]
async fn group_before_correction() {
    use orchest::{
        model::{ContentBlock, Role},
        session::input::{self, Command, Mode, Submission},
    };
    let d = tempfile::tempdir().unwrap();
    let db = Arc::new(Db::open(d.path().join("db")).unwrap());
    let host = Arc::new(FakeHost {
        multiple: true,
        ..Default::default()
    });
    let key = host.start(db.clone(), d.path()).await;
    let view = inspect(&*db, "s", clock).await.unwrap().approvals.remove(0);
    for (id, mode) in [
        ("next", Mode::FollowUp),
        ("edit", Mode::Correction { work: view.work }),
    ] {
        input::request(
            &*db,
            "s",
            Some(&key.address),
            Command::Submit(Submission {
                id: id.into(),
                role: Role::User,
                mode,
                content: vec![ContentBlock::Text(id.into())],
            }),
        )
        .await
        .unwrap();
    }
    decide(
        &*db,
        &Reply {
            key: key.clone(),
            action: Action::Approve,
            audit: "op".into(),
        },
        clock,
    )
    .await
    .unwrap();
    let observation = inspect(&*db, "s", clock).await.unwrap().observation;
    let (h, _events) = AgentRun::continue_approval(
        host.config(db, d.path()),
        key,
        observation,
        host.clone(),
        host.registry(),
    )
    .await
    .unwrap();
    h.wait().await;
    assert_eq!(host.calls.lock().unwrap().len(), 1);
    let m = host.messages.lock().unwrap();
    assert_eq!(m.len(), 3);
    let group = &m[1][m[1].len() - 2].content;
    assert_eq!(group.len(), 2);
    for (b, id) in group.iter().zip(["b", "d"]) {
        assert!(matches!(b,ContentBlock::ToolResult{tool_use_id,..} if tool_use_id==id))
    }
    assert_eq!(
        m[1].last().unwrap().content,
        [ContentBlock::Text("edit".into())]
    );
    assert_eq!(
        m[2].last().unwrap().content,
        [ContentBlock::Text("next".into())]
    );
}

#[tokio::test]
async fn structured_reply_after_reopening_an_approval_dispatches_once() {
    use orchest::run::RunOutcome;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("db");
    let host = Arc::new(FakeHost {
        structured: true,
        ..Default::default()
    });
    let key = host
        .start(Arc::new(Db::open(&path).unwrap()), d.path())
        .await;
    assert!(host.calls.lock().unwrap().is_empty());
    let db = Arc::new(Db::open(&path).unwrap());
    decide(
        &*db,
        &Reply {
            key: key.clone(),
            action: Action::Approve,
            audit: "op".into(),
        },
        clock,
    )
    .await
    .unwrap();
    let observation = inspect(&*db, "s", clock).await.unwrap().observation;
    let mut bad = host.config(db.clone(), d.path());
    bad.runtime.result_schema = Some(serde_json::json!({"type":"string"}));
    let (h, mut events) =
        AgentRun::continue_approval(bad, key.clone(), observation, host.clone(), host.registry())
            .await
            .unwrap();
    while events.recv().await.is_some() {}
    assert!(matches!(h.outcome(), Ok(RunOutcome::Failed { .. })));
    assert!(host.calls.lock().unwrap().is_empty());
    let observation = inspect(&*db, "s", clock).await.unwrap().observation;
    let (h, mut events) = AgentRun::continue_approval(
        host.config(db, d.path()),
        key,
        observation,
        host.clone(),
        host.registry(),
    )
    .await
    .unwrap();
    while events.recv().await.is_some() {}
    assert!(
        matches!(h.outcome(), Ok(RunOutcome::Completed { output, .. }) if output == serde_json::json!({"ack":true}))
    );
    assert_eq!(host.calls.lock().unwrap().len(), 1);
    assert_eq!(host.messages.lock().unwrap().len(), 2);
}
