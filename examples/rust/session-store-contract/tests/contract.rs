mod support;
use orchest::{
    run::AgentConfig,
    session::{InMemorySessionStore, SessionStore, SqliteSessionStore},
};
use orchest_session_contract::{
    check_guarded, check_log, check_reliable, check_reopened, check_unsupported, stage_crash, Check,
};
use std::{path::Path, sync::Arc, time::Duration};
use tempfile::tempdir;
use tokio::{process::Command, time::timeout};

fn open(kind: &str, root: &Path) -> Check<Arc<dyn SessionStore>> {
    match kind {
        "sqlite" => Ok(Arc::new(SqliteSessionStore::open(
            root.join("store.sqlite"),
        )?)),
        "host" => Ok(Arc::new(support::FileStore(root.to_owned()))),
        _ => Err("bad test adapter".into()),
    }
}

#[tokio::test]
async fn capabilities_follow_the_installed_store() -> Check {
    let cfg = AgentConfig::new("host", Default::default());
    let caps = cfg.capabilities();
    assert!(!caps.resume && !caps.reliable_input && !caps.conditional_resume);
    let memory = Arc::new(InMemorySessionStore::default());
    let caps = cfg.with_session_store(memory.clone(), "s").capabilities();
    assert!(caps.resume && caps.conditional_resume && !caps.reliable_input);
    check_log(&InMemorySessionStore::default()).await?;
    check_unsupported(&InMemorySessionStore::default()).await?;
    check_guarded(memory.clone(), memory).await
}

async fn durable(kind: &str) -> Check {
    let logs = tempdir()?;
    check_log(&*open(kind, logs.path())?).await?;
    let guarded = tempdir()?;
    check_guarded(open(kind, guarded.path())?, open(kind, guarded.path())?).await?;
    let inputs = tempdir()?;
    let first = open(kind, inputs.path())?;
    let caps = AgentConfig::new("host", Default::default())
        .with_session_store(first.clone(), "s")
        .capabilities();
    assert!(caps.resume && caps.conditional_resume && caps.reliable_input);
    check_reliable(&*first, &*open(kind, inputs.path())?).await?;

    let crash = tempdir()?;
    let status = timeout(
        Duration::from_secs(30),
        Command::new(std::env::current_exe()?)
            .args(["--ignored", "--exact", "child_after_flush", "--nocapture"])
            .env("ORCHEST_FIXTURE_KIND", kind)
            .env("ORCHEST_FIXTURE_DIR", crash.path())
            .kill_on_drop(true)
            .status(),
    )
    .await??;
    assert_eq!(
        status.code(),
        Some(73),
        "child did not reach the crash point"
    );
    let address = serde_json::from_slice(&tokio::fs::read(crash.path().join("witness")).await?)?;
    check_reopened(&*open(kind, crash.path())?, &address).await
}
#[tokio::test]
async fn sqlite_independent_handles_and_crash() -> Check {
    durable("sqlite").await
}
#[tokio::test]
async fn host_independent_handles_and_crash() -> Check {
    durable("host").await
}

#[tokio::test]
#[ignore = "invoked by both durable tests in a disposable child process"]
async fn child_after_flush() -> Check {
    let dir = std::env::var_os("ORCHEST_FIXTURE_DIR").ok_or("run via the parent test")?;
    let path = Path::new(&dir);
    let store = open(&std::env::var("ORCHEST_FIXTURE_KIND")?, path)?;
    let (address, _lease) = stage_crash(&*store).await?;
    tokio::fs::write(path.join("witness"), serde_json::to_vec(&address)?).await?;
    // Skip all Rust destructors, including the writer lease.
    std::process::exit(73)
}
