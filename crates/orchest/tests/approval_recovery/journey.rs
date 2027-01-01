//! Two real preflight compactions around a single parked tool call.
use super::{
    child, run, AgentRun, Arc, Db, FakeHost, Path, RuntimeEvent, SeqCst, SessionError,
    SessionStore, K,
};
use orchest::session::approval::{
    decide, inspect, system_clock, Action, Fact, Key, Reply, Report, Stage, View,
};
use orchest::{
    model::{ContentBlock as Block, Message, Role},
    run::{AgentConfig, CompactionConfig},
    session::{
        input::{self, Command, Mode, Submission},
        inspection::{inspect_session, Outcome},
        SessionLog,
    },
    tool::registry::ToolRegistry,
};

fn config(host: &Arc<FakeHost>, db: Arc<Db>, d: &Path) -> AgentConfig {
    let mut cfg = host.config(db, d);
    // Each half fits on its own. Together they require preflight compaction.
    cfg.model.spec.context_window_size = Some(1024);
    cfg.runtime.compaction = Some(CompactionConfig {
        threshold: 1.0,
        recent_messages: 1,
    });
    cfg
}
fn text(s: String) -> Vec<Block> {
    vec![Block::Text(s)]
}

pub(super) async fn start(d: &Path) {
    let db = Arc::new(Db::open(d.join("db")).unwrap());
    let host = Arc::new(FakeHost {
        real_clock: true,
        summary: Some("first-summary"),
        ..Default::default()
    });
    let history = vec![
        Message {
            role: Role::User,
            content: text(" old".repeat(650)),
        },
        Message {
            role: Role::Assistant,
            content: text("old-answer".into()),
        },
    ];
    let current = " publish".repeat(520);
    let (h, mut events) = AgentRun::start_with_messages(
        config(&host, db, d),
        history,
        current.clone().into(),
        host.clone(),
        host.registry(),
    );
    let mut opened = 0;
    while let Some(e) = events.recv().await {
        match e {
            RuntimeEvent::RequestOpened { .. } => opened += 1,
            RuntimeEvent::RunFailed { error, .. } => panic!("{error}"),
            _ => (),
        }
    }
    h.wait().await;
    assert_eq!(opened, 1);
    assert_eq!(host.hook.load(SeqCst), 1);
    assert!(host.calls.lock().unwrap().is_empty());
    check_compaction(&host, "old-answer", "first-summary", &current);
}

fn check_compaction(host: &FakeHost, old: &str, summary: &str, current: &str) {
    let summaries = host.summaries.lock().unwrap();
    let messages = host.messages.lock().unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(messages.len(), 1);
    let source = serde_json::to_string(&summaries[0]).unwrap();
    let sent = serde_json::to_string(&messages[0]).unwrap();
    assert!(source.contains(old));
    assert!(!source.contains(current));
    assert!(sent.contains(summary) && sent.contains(current));
    assert!(!sent.contains(old));
}

pub(super) async fn reopen(d: &Path) -> Report {
    child(d, "compact").await;
    let path = d.join("db");
    let db = Db::open(path.clone()).unwrap();
    let original = db.read("s", 1).await.unwrap();
    let reader = Db::open_reader(path).await.unwrap();
    let a = inspect_session(&reader, "s").await.unwrap();
    assert_eq!(a, inspect_session(&reader, "s").await.unwrap());
    let report = inspect(&reader, "s", system_clock).await.unwrap();
    assert_eq!(a.observation.as_ref(), Some(&report.observation));
    // Generic inspection only reports what its reader can prove. The
    // SQLite approval reader also verifies the durable input prefix.
    assert_eq!(report.durable_seq, Some(report.observation.seq));
    assert_eq!(report.approvals.len(), 1);
    assert_eq!(report.approvals[0].stage, Stage::Waiting);
    assert_eq!(original, db.read("s", 1).await.unwrap());
    report
}

async fn correct(db: &Db, wait: &View) -> input::Receipt {
    let cmd = Command::Submit(Submission {
        id: "edit".into(),
        role: Role::User,
        mode: Mode::Correction { work: wait.work },
        content: text("correct-scope".into()),
    });
    input::request(db, "s", Some(&wait.key.address), cmd)
        .await
        .unwrap()
}

pub(super) async fn reject_stale(d: &Path, db: Arc<Db>, before: &Report) {
    let host = Arc::new(FakeHost {
        real_clock: true,
        ..Default::default()
    });
    let prefix = db.read("s", 1).await.unwrap();
    let result = AgentRun::continue_approval(
        host.config(db.clone(), d),
        before.approvals[0].key.clone(),
        before.observation.clone(),
        host.clone(),
        host.registry(),
    )
    .await;
    assert!(matches!(result, Err(SessionError::StaleObservation)));
    assert!(host.calls.lock().unwrap().is_empty());
    assert_eq!(prefix, db.read("s", 1).await.unwrap());
}

async fn approve(db: &Db, key: Key) -> View {
    decide(
        db,
        &Reply {
            key,
            action: Action::Approve,
            audit: "operator".into(),
        },
        system_clock,
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn four_stages() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let before = reopen(d).await;
    let wait = &before.approvals[0];
    let db = Arc::new(Db::open(d.join("db")).unwrap());
    let receipt = correct(&db, wait).await;
    assert_eq!(
        receipt.status.as_ref().unwrap().state,
        input::State::Accepted
    );
    assert_eq!(receipt.observed, correct(&db, wait).await.observed);
    let approved = approve(&db, wait.key.clone()).await;
    assert_eq!(approved.stage, Stage::Revalidate);
    assert!(approved.dispatch.is_none());
    reject_stale(d, db.clone(), &before).await;
    let host = Arc::new(FakeHost {
        real_clock: true,
        ..Default::default()
    });
    run(d, db, host.clone()).await.unwrap();
    assert_eq!(host.hook.load(SeqCst), 0);
    assert_eq!(
        *host.calls.lock().unwrap(),
        vec![serde_json::json!({"value":"effective-secret"})]
    );
    {
        let messages = host.messages.lock().unwrap();
        assert_eq!(messages.len(), 1);
        let all = messages[0].iter().flat_map(|m| &m.content);
        assert_eq!(
            all.clone()
                .filter(|b| matches!(b, Block::Text(s) if s=="correct-scope"))
                .count(),
            1
        );
        let mut blocks = all.rev();
        assert!(matches!(blocks.next(),Some(Block::Text(s)) if s=="correct-scope"));
        assert!(
            matches!(blocks.next(),Some(Block::ToolResult{tool_use_id,..}) if tool_use_id=="b")
        );
        assert!(matches!(blocks.next(),Some(Block::ToolUse{id,..}) if id=="b"));
    }
    finish(d, &before).await;
}

pub(super) async fn finish(d: &Path, before: &Report) {
    let path = d.join("db");
    let db = Arc::new(Db::open(&path).unwrap());
    let settled = inspect(&*db, "s", system_clock).await.unwrap();
    let wait = &settled.approvals[0];
    assert_eq!(wait.stage, Stage::Settled);
    assert_eq!(wait.key, before.approvals[0].key);
    let host = Arc::new(FakeHost {
        real_clock: true,
        summary: Some("second-summary"),
        ..Default::default()
    });
    let current = " continue".repeat(550);
    let (h, mut events) = AgentRun::resume_with_input(
        config(&host, db, d),
        current.clone().into(),
        host.clone(),
        ToolRegistry::new(),
    )
    .await
    .unwrap();
    while let Some(e) = events.recv().await {
        if let RuntimeEvent::RunFailed { error, .. } = e {
            panic!("{error}");
        }
    }
    h.wait().await;
    check_compaction(&host, "correct-scope", "second-summary", &current);
    let db = Arc::new(Db::open(path).unwrap());
    let after = inspect(&*db, "s", system_clock).await.unwrap();
    assert_eq!(after.approvals, settled.approvals);
    let events = db.read("s", 1).await.unwrap();
    let log = SessionLog::from_events(events.clone()).unwrap();
    let status = log.projection().inputs.status("edit").unwrap();
    assert_eq!(status.work, Some(wait.work));
    assert_eq!(status.state, input::State::Completed);
    assert_eq!(correct(&db, wait).await.status.as_ref(), Some(status));
    assert_eq!(approve(&db, wait.key.clone()).await, *wait);
    reject_stale(d, db.clone(), &settled).await;
    assert_eq!(events, db.read("s", 1).await.unwrap());
    assert_eq!(
        inspect_session(&*db, "s")
            .await
            .unwrap()
            .terminal
            .unwrap()
            .kind,
        Outcome::Completed
    );
    assert_boundaries(&db, true).await;
}

async fn assert_boundaries(db: &Db, compact: bool) {
    let events = db.read("s", 1).await.unwrap();
    let boundaries: Vec<_> = events
        .iter()
        .filter_map(|e| match e.kind {
            K::Compacted { .. } => Some("compact"),
            K::ApprovalV1 {
                fact: Fact::AwaitFirst(_),
            } => Some("wait"),
            K::InputV1 {
                fact: input::Fact::Accepted { .. },
            } => Some("accept"),
            K::ApprovalV1 {
                fact: Fact::Decision(_),
            } => Some("approve"),
            K::ToolDispatched { .. } => Some("dispatch"),
            K::ToolResult { .. } => Some("result"),
            K::InputV1 {
                fact: input::Fact::Included { .. },
            } => Some("include"),
            _ => None,
        })
        .collect();
    let mut expected = vec!["wait", "accept", "approve", "dispatch", "result", "include"];
    if compact {
        expected.insert(0, "compact");
        expected.push("compact");
    }
    assert_eq!(boundaries, expected);
}

fn managed(host: &Arc<FakeHost>, db: Arc<Db>, d: &Path, value: &str) -> AgentConfig {
    use serde_json::json;
    let mut cfg = config(host, db, d);
    let r = json!({"scope":"org","generation":"1","object":"doc","revision":value,"range":"all"});
    cfg.context = Some(
        serde_json::from_value(json!({"allow_history":true,"require_current":[r],
        "facts":{"current":[r],"values":[{"resource":r,"text":value}]}}))
        .unwrap(),
    );
    cfg
}

pub(super) async fn open_managed(d: &Path) -> Report {
    let db = Arc::new(Db::open(d.join("db")).unwrap());
    let host = Arc::new(FakeHost {
        real_clock: true,
        summary: Some("unexpected"),
        ..Default::default()
    });
    let (h, mut events) = AgentRun::start(
        managed(&host, db.clone(), d, "first-view"),
        "publish".into(),
        host.clone(),
        host.registry(),
    );
    while let Some(e) = events.recv().await {
        if let RuntimeEvent::RunFailed { error, .. } = e {
            panic!("{error}");
        }
    }
    h.wait().await;
    assert!(host.calls.lock().unwrap().is_empty());
    assert!(host.summaries.lock().unwrap().is_empty());
    assert!(serde_json::to_string(&host.messages.lock().unwrap()[0])
        .unwrap()
        .contains("first-view"));
    let report = inspect(&*db, "s", system_clock).await.unwrap();
    assert_eq!(report.approvals[0].stage, Stage::Waiting);
    report
}

pub(super) async fn managed_finish(d: &Path, before: &Report) {
    let db = Db::open(d.join("db")).unwrap();
    let report = inspect(&db, "s", system_clock).await.unwrap();
    assert_eq!(report.approvals[0].stage, Stage::Settled);
    assert_eq!(report.approvals[0].key, before.approvals[0].key);
    let events = db.read("s", 1).await.unwrap();
    let data = serde_json::to_string(&events).unwrap();
    assert!(!data.contains("first-view") && !data.contains("second-view"));
    let log = SessionLog::from_events(events).unwrap();
    assert_eq!(
        log.projection().inputs.status("edit").unwrap().state,
        input::State::Completed
    );
    assert_boundaries(&db, false).await;
}

#[tokio::test]
async fn managed_four_stages() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let before = open_managed(d).await;
    let db = Arc::new(Db::open(d.join("db")).unwrap());
    let wait = &before.approvals[0];
    correct(&db, wait).await;
    approve(&db, wait.key.clone()).await;
    reject_stale(d, db.clone(), &before).await;
    let host = Arc::new(FakeHost {
        real_clock: true,
        summary: Some("unexpected"),
        ..Default::default()
    });
    let report = inspect(&*db, "s", system_clock).await.unwrap();
    let (h, mut events) = AgentRun::continue_approval(
        managed(&host, db, d, "second-view"),
        wait.key.clone(),
        report.observation,
        host.clone(),
        host.registry(),
    )
    .await
    .unwrap();
    while let Some(e) = events.recv().await {
        if let RuntimeEvent::RunFailed { error, .. } = e {
            panic!("{error}");
        }
    }
    h.wait().await;
    assert_eq!(
        *host.calls.lock().unwrap(),
        vec![serde_json::json!({"value":"effective-secret"})]
    );
    let sent = serde_json::to_string(&*host.messages.lock().unwrap()).unwrap();
    assert!(sent.contains("second-view") && !sent.contains("first-view"));
    assert_eq!(sent.matches("correct-scope").count(), 1);
    assert!(host.summaries.lock().unwrap().is_empty());
    managed_finish(d, &before).await;
}
