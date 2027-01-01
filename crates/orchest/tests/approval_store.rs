#![cfg(feature = "sqlite-session")]
use orchest::{
    model::ContentBlock,
    session::{
        approval::*,
        input::{self, Command},
        inspection::ExecutionDescription,
        SessionEventKind as K, SessionLog, SessionMeta, SessionStore, SqliteSessionStore as Db,
    },
};
#[tokio::test]
async fn conditional_decisions() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("sessions");
    let db = Db::open(&path).unwrap();
    let other = Db::open(&path).unwrap();
    let mut log = SessionLog::new();
    log.append(K::RunStarted {
        run_id: Default::default(),
        agent_name: "a".into(),
    });
    log.append(K::InputV1 {
        fact: input::Fact::Start,
    });
    log.append(K::StepStarted { step: 0 });
    log.append(K::AssistantMessage {
        content: vec![ContentBlock::ToolUse {
            id: "b".into(),
            name: "send".into(),
            input: serde_json::json!({}),
        }],
    });
    db.put_meta(&SessionMeta::new("id", "a")).await.unwrap();
    db.append("id", log.events()).await.unwrap();
    log.mark_persisted();
    let address = input::request(&db, "id", None, Command::Inspect)
        .await
        .unwrap()
        .address;
    let key = Key {
        address,
        request: "req".into(),
        revision: log.next_seq(),
    };
    let w = Wait {
        key: key.clone(),
        work: 2,
        launch: 1,
        step: 0,
        call: "b".into(),
        tool: "send".into(),
        attempt: 1,
        expires_ms: 100,
        execution: ExecutionDescription {
            authorization_domain: Some("d".into()),
            policy_revision: Some("v".into()),
            tools: Some([("send".into(), Some("r".into()))].into()),
            ..Default::default()
        }
        .fingerprint(),
        reference: uuid::Uuid::new_v4(),
        digest: "secret".into(),
        budget: Default::default(),
    };
    log.append(K::ApprovalV1 {
        fact: Fact::AwaitFirst(Box::new(w)),
    });
    db.append("id", log.unpersisted()).await.unwrap();
    let mut reply = Reply {
        key,
        action: Action::Approve,
        audit: "a".into(),
    };
    let lease = db.acquire_writer("id").await.unwrap();
    let before = inspect(&other, "id", || Some(1)).await.unwrap();
    assert_eq!(
        decide(&other, &reply, || Some(1)).await,
        Err(ApprovalError::Busy)
    );
    drop(lease);
    assert_eq!(
        decide(&db, &reply, || Some(100)).await,
        Err(ApprovalError::Expired)
    );
    reply.key.revision += 1;
    assert_eq!(
        decide(&db, &reply, || Some(1)).await,
        Err(ApprovalError::Stale)
    );
    reply.key.revision -= 1;
    let first = decide(&db, &reply, || Some(3)).await.unwrap();
    assert_eq!(first, decide(&other, &reply, || Some(4)).await.unwrap());
    reply.action = Action::Deny;
    assert_eq!(
        decide(&db, &reply, || Some(4)).await,
        Err(ApprovalError::Conflict)
    );
    reply.action = Action::Cancel;
    assert_eq!(
        decide(&db, &reply, || Some(5)).await.unwrap().stage,
        Stage::Cancelled
    );
    let after = inspect(&db, "id", || Some(6)).await.unwrap();
    assert_eq!(after.observation.seq, before.observation.seq + 2);
    assert_eq!(after.approvals[0].decided_ms, Some(3));
}
