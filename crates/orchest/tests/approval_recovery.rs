#![cfg(feature = "sqlite-session")]
mod approval_support;
#[path = "approval_recovery/journey.rs"]
mod journey;
use approval_support::*;
use async_trait::async_trait;
use orchest::{
    events::RuntimeEvent,
    run::AgentRun,
    session::{
        approval::*,
        inspection::{InspectionError, SessionReader, Snapshot},
        SessionError, SessionEvent, SessionEventKind as K, SessionMeta, SessionStore,
        SqliteSessionStore as Db,
    },
};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering::SeqCst},
        Arc,
    },
    time::Duration,
};
struct FakeStore {
    db: Db,
    point: String,
    armed: AtomicBool,
}
async fn stop_here() {
    tokio::fs::write(std::env::var("ORCHEST_APPROVAL_READY").unwrap(), "ready")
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

        if self.point == "uncertain" && self.armed.load(SeqCst) {
            s.durable_seq = s.durable_seq.map(|v| v - 1);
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
            let arm = match &e.kind {
                K::ApprovalV1 {
                    fact: Fact::AwaitFirst(_),
                } => self.point == "wait",
                K::ApprovalV1 {
                    fact: Fact::Decision(_),
                } => matches!(self.point.as_str(), "decision" | "decision-error"),
                K::ToolDispatched { .. } => matches!(
                    self.point.as_str(),
                    "marker" | "lost" | "retained" | "uncertain"
                ),
                K::ToolResult { .. } => self.point == "result",
                _ => false,
            };
            if arm {
                self.armed.store(true, SeqCst);
            }
        }
        Ok(())
    }
    async fn read(&self, id: &str, from: u64) -> Result<Vec<SessionEvent>, SessionError> {
        self.db.read(id, from).await
    }
    async fn flush(&self, id: &str) -> Result<(), SessionError> {
        self.db.flush(id).await?;
        if self.armed.load(SeqCst) {
            if matches!(
                self.point.as_str(),
                "lost" | "retained" | "uncertain" | "decision-error"
            ) {
                return Err(SessionError::Storage("injected".into()));
            }
            stop_here().await;
        }
        Ok(())
    }
    async fn delete(&self, id: &str) -> Result<(), SessionError> {
        self.db.delete(id).await
    }
    async fn list(&self) -> Result<Vec<String>, SessionError> {
        self.db.list().await
    }
}
fn worker(d: &Path) -> Arc<FakeHost> {
    Arc::new(FakeHost {
        journal: Some(d.join("sent")),
        ..Default::default()
    })
}
fn store(d: &Path, point: &str) -> Arc<FakeStore> {
    Arc::new(FakeStore {
        db: Db::open(d.join("db")).unwrap(),
        point: point.into(),
        armed: false.into(),
    })
}
async fn approve(db: &dyn SessionStore, key: Key) -> Result<View, ApprovalError> {
    decide(
        db,
        &Reply {
            key,
            action: Action::Approve,
            audit: "test".into(),
        },
        clock,
    )
    .await
}
async fn run(d: &Path, db: Arc<dyn SessionStore>, host: Arc<FakeHost>) -> Result<(), SessionError> {
    run_with_context(d, db, host, false).await
}
async fn run_with_context(
    d: &Path,
    db: Arc<dyn SessionStore>,
    host: Arc<FakeHost>,
    managed: bool,
) -> Result<(), SessionError> {
    let now: Clock = if host.real_clock { system_clock } else { clock };
    let report = inspect(&*db, "s", now).await.unwrap();
    let mut cfg = host.config(db, d);
    if managed {
        cfg.context = Some(orchest::run::context::ContextConfig::authorized());
    }
    let (h, mut events) = AgentRun::continue_approval(
        cfg,
        report.approvals[0].key.clone(),
        report.observation,
        host.clone(),
        host.registry(),
    )
    .await?;
    while let Some(e) = events.recv().await {
        if let RuntimeEvent::RequestOpened { request } = e {
            assert_eq!(request.kind.as_str(), "retry_approval");
            stop_here().await;
        }
    }
    h.wait().await;
    if let Some(messages) = host.messages.lock().unwrap().first() {
        assert!(messages.iter().flat_map(|m|&m.content).any(|b| matches!(b,orchest::model::ContentBlock::ToolResult{tool_use_id,..} if tool_use_id=="b")));
    }
    Ok(())
}

#[tokio::test]
async fn crash_child() {
    let Ok(point) = std::env::var("ORCHEST_APPROVAL_POINT") else {
        return;
    };
    let dir = std::path::PathBuf::from(std::env::var("ORCHEST_APPROVAL_DIR").unwrap());
    let d = dir.as_path();
    if point == "compact" {
        return journey::start(d).await;
    }
    let db = store(d, &point);
    match point.as_str() {
        "wait" => {
            worker(d).start(db, d).await;
        }
        "decision" | "offline" => {
            let r = inspect(&*db, "s", clock).await.unwrap();
            approve(&*db, r.approvals[0].key.clone()).await.unwrap();
            assert_eq!(point, "offline");
            return;
        }
        _ => run(d, db, worker(d)).await.unwrap(),
    }
    panic!("barrier not reached");
}
async fn child(d: &Path, point: &str) {
    let ready = d.join("ready");
    let mut c = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_child", "--nocapture"])
        .env("ORCHEST_APPROVAL_POINT", point)
        .env("ORCHEST_APPROVAL_DIR", d)
        .env("ORCHEST_APPROVAL_READY", &ready)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    if matches!(point, "offline" | "compact") {
        assert!(c.wait().await.unwrap().success());
        return;
    }
    tokio::time::timeout(Duration::from_secs(15), async {
        while !tokio::fs::try_exists(&ready).await.unwrap() {
            assert!(c.try_wait().unwrap().is_none(), "{point}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    if point == "wait" || point == "decision" {
        let observer = Db::open(d.join("db")).unwrap();
        let report = inspect(&observer, "s", clock).await.unwrap();
        assert_eq!(
            approve(&observer, report.approvals[0].key.clone()).await,
            Err(ApprovalError::Busy)
        );
    }
    c.kill().await.unwrap();
    tokio::fs::remove_file(ready).await.unwrap();
}
async fn count(d: &Path) -> usize {
    let mut files = tokio::fs::read_dir(d.join("sent")).await.unwrap();
    let mut n = 0;
    while let Some(f) = files.next_entry().await.unwrap() {
        assert_eq!(tokio::fs::read(f.path()).await.unwrap(), b"sent");
        n += 1;
    }
    n
}
#[tokio::test]
async fn hard_exit() {
    for managed in [false, true] {
        for (point, before, extra, stage) in [
            ("wait", 0, 1, Stage::Revalidate),
            ("decision", 0, 1, Stage::Revalidate),
            ("marker", 0, 0, Stage::Unknown),
            ("effect", 1, 0, Stage::Unknown),
            ("result", 1, 0, Stage::Settled),
            ("retry", 1, 0, Stage::Unknown),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let d = dir.path();
            tokio::fs::create_dir(d.join("sent")).await.unwrap();
            child(d, "wait").await;
            let db = Arc::new(Db::open(d.join("db")).unwrap());
            let key = inspect(&*db, "s", clock).await.unwrap().approvals[0]
                .key
                .clone();
            if point != "decision" {
                child(d, "offline").await;
            }
            assert_eq!(count(d).await, 0);
            if point != "wait" {
                child(d, point).await;
            }
            let r = inspect(&*db, "s", clock).await.unwrap();
            assert_eq!(r.approvals[0].key, key);
            assert_eq!(r.approvals[0].stage, stage, "{point}");
            assert_eq!(count(d).await, before);
            let resumed = worker(d);
            run_with_context(d, db.clone(), resumed.clone(), managed)
                .await
                .unwrap();
            assert_eq!(resumed.messages.lock().unwrap().len(), 1);
            let end = inspect(&*db, "s", clock).await.unwrap();
            assert_eq!(count(d).await, before + extra, "{point}");
            let v = &end.approvals[0];
            assert!(v.result.is_some(), "{point}");
            assert_eq!(v.stage == Stage::Unknown, stage == Stage::Unknown);
            if point == "result" {
                assert_eq!(v.result, r.approvals[0].result);
            }
            eprintln!("{point} {before} + {extra} managed={managed}");
        }
    }
}
#[tokio::test]
async fn flush_failure() {
    for point in ["lost", "retained", "uncertain", "decision-error"] {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        tokio::fs::create_dir(d.join("sent")).await.unwrap();
        let db = store(d, point);
        let key = worker(d).start(db.clone(), d).await;
        let decision = approve(&*db, key).await;
        if point == "decision-error" {
            assert!(decision.is_err());
            assert_eq!(count(d).await, 0);
            continue;
        }
        decision.unwrap();
        run(d, db.clone(), worker(d)).await.unwrap();
        assert!(db.armed.load(SeqCst));
        assert_eq!(count(d).await, 0);
        if point == "uncertain" {
            assert_eq!(
                inspect(&*db, "s", clock).await.unwrap().approvals[0].stage,
                Stage::Unconfirmed
            );
            assert!(matches!(
                run(d, db, worker(d)).await,
                Err(SessionError::Approval(ApprovalError::Pending))
            ));
            assert_eq!(count(d).await, 0);
            continue;
        }
        drop(db);
        let path = d.join("db");
        if point == "lost" {
            let p = path.clone();
            tokio::task::spawn_blocking(move||{
                let conn=rusqlite::Connection::open(p).unwrap();
                assert_eq!(conn.execute("DELETE FROM session_events WHERE seq=(SELECT max(seq) FROM session_events)",[]).unwrap(),1);
            }).await.unwrap();
        }
        let db = Arc::new(Db::open(path).unwrap());
        assert_eq!(
            inspect(&*db, "s", clock).await.unwrap().approvals[0].stage,
            if point == "lost" {
                Stage::Revalidate
            } else {
                Stage::Unknown
            }
        );
        run(d, db, worker(d)).await.unwrap();
        assert_eq!(count(d).await, usize::from(point == "lost"));
    }
}

/// Run with an isolated wheel interpreter and the installed npm package path.
#[tokio::test]
#[ignore = "requires installed SDKs via ORCHEST_TEST_PYTHON and ORCHEST_TEST_NODE"]
async fn cross_language() {
    installed_journey("managed").await;
    installed_journey("original").await;
}

#[tokio::test]
#[ignore = "requires installed SDKs via ORCHEST_TEST_PYTHON and ORCHEST_TEST_NODE"]
async fn cross_language_denied() {
    installed_journey("denied").await;
}

async fn installed_journey(mode: &str) {
    let managed = mode != "original";
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let path = d.join("db");
    let before = if managed {
        journey::open_managed(d).await
    } else {
        journey::reopen(d).await
    };
    let db = Arc::new(Db::open(&path).unwrap());
    let key = &before.approvals[0].key;
    let python = std::env::var("ORCHEST_TEST_PYTHON").unwrap();
    let node = std::env::var("ORCHEST_TEST_NODE").unwrap();
    let py = include_str!("fixtures/approval/decide.py");
    let js = r#"
const {approvalSession}=require(process.argv[1]);
approvalSession({sqlitePath:process.argv[2],sessionId:'s'}).then(r=>console.log(JSON.stringify(r.report)));
"#;
    for phase in ["approve", "continue", "done"] {
        let report = inspect(&*db, "s", system_clock).await.unwrap();
        assert_eq!(&report.approvals[0].key, key);
        if phase == "approve" {
            assert_eq!(report.observation, before.observation);
        }
        let n = tokio::process::Command::new("node")
            .args(["-e", js, &node])
            .arg(&path)
            .output()
            .await
            .unwrap();
        let p = tokio::process::Command::new(&python)
            .args(["-I", "-c", py])
            .arg(&path)
            .arg(phase)
            .output()
            .await
            .unwrap();
        for o in [p, n] {
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
            assert_eq!(v, serde_json::to_value(&report).unwrap());
            for private in ["effective-secret", "private-audit", "reference", "digest"] {
                assert!(!v.to_string().contains(private));
            }
        }
        if phase == "continue" {
            assert_eq!(report.approvals[0].stage, Stage::Revalidate);
            assert!(report.approvals[0].dispatch.is_none());
            journey::reject_stale(d, db.clone(), &before).await;
            let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/sdk-runtime-events.json");
            let prefix = db.read("s", 1).await.unwrap();
            let output = tokio::time::timeout(
                Duration::from_secs(45),
                tokio::process::Command::new("node")
                    .kill_on_drop(true)
                    .args(["-e", include_str!("fixtures/approval/continue.cjs"), &node])
                    .arg(&path)
                    .arg(fixture)
                    .arg(mode)
                    .output(),
            )
            .await
            .expect("Node takeover timed out")
            .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            if mode == "denied" {
                assert_eq!(prefix, db.read("s", 1).await.unwrap());
                assert_eq!(
                    serde_json::to_value(report).unwrap(),
                    serde_json::to_value(inspect(&*db, "s", system_clock).await.unwrap()).unwrap()
                );
                return;
            }
        }
    }
    drop(db);
    if managed {
        journey::managed_finish(d, &before).await;
    } else {
        journey::finish(d, &before).await;
    }
}
