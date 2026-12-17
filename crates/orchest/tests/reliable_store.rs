#![cfg(feature = "sqlite-session")]
use orchest::{
    model::{ContentBlock, Role},
    session::{input::*, *},
};
#[tokio::test]
async fn exclusive_and_restart() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("session.db");
    let store = SqliteSessionStore::open(&path).unwrap();
    let id = "s";
    let mut log = SessionLog::new();
    log.append(SessionEventKind::RunStarted {
        run_id: Default::default(),
        agent_name: "a".into(),
    });
    store.put_meta(&SessionMeta::new(id, "a")).await.unwrap();
    store.append(id, log.events()).await.unwrap();
    let address = request(&store, id, None, Command::Inspect)
        .await
        .unwrap()
        .address;
    let cmd = Command::Submit(Submission {
        id: "x".into(),
        mode: Mode::FollowUp,
        role: Role::User,
        content: vec![ContentBlock::Text("hi".into())],
    });
    let lease = store.acquire_writer(id).await.unwrap();
    assert_eq!(
        request(&store, id, Some(&address), cmd.clone())
            .await
            .unwrap_err(),
        InputError::Busy
    );
    assert!(store.delete(id).await.is_err());
    drop(lease);
    let submit = request(&store, id, Some(&address), cmd.clone())
        .await
        .unwrap();
    drop(store);
    let store = SqliteSessionStore::open(&path).unwrap();
    let retry = request(&store, id, Some(&address), cmd.clone())
        .await
        .unwrap();
    assert_eq!(submit.status, retry.status);
    assert_eq!(retry.durable, Some(2));
    store.delete(id).await.unwrap();
    store.put_meta(&SessionMeta::new(id, "a")).await.unwrap();
    assert_eq!(
        request(&store, id, Some(&address), cmd.clone())
            .await
            .unwrap_err(),
        InputError::Stale
    );
    store.append(id, log.events()).await.unwrap();
    let new = request(&store, id, None, Command::Inspect)
        .await
        .unwrap()
        .address;
    assert_ne!(new, address);
    assert_eq!(
        request(&store, id, Some(&new), cmd).await.unwrap().status,
        submit.status
    );
    assert_eq!(
        request(&InMemorySessionStore::default(), id, None, Command::Inspect)
            .await
            .unwrap_err(),
        InputError::Unsupported
    );
}
#[test]
fn sdk_submission() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/sdk-runtime-events.json")).unwrap();
    for e in fixture["input_errors"].as_array().unwrap() {
        let error: InputError = serde_json::from_value(e.clone()).unwrap();
        assert_eq!(serde_json::to_value(error).unwrap(), *e);
    }
    for v in fixture["input_states"].as_array().unwrap() {
        let state: State = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(state).unwrap(), *v);
    }
    let cmd: Command = serde_json::from_value(fixture["reliable"].clone()).unwrap();
    let Command::Submit(content) = cmd else {
        panic!("expected submit")
    };
    assert_eq!(content.mode, Mode::FollowUp);
    assert!(content.checksum().is_ok());
}
