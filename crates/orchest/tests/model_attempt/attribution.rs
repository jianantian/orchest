//! Public consumer checks. Only a host can attest admission, billing and acceptance.
use super::*;
use orchest::{
    hook::{Hook, HookAction, ModelHookContext},
    session::{
        evidence::{
            AdapterFailure, EvidenceEventKind, EvidenceKind as K, EvidenceLimits, EvidenceStore,
            HookDisposition,
        },
        input::{request, Command},
        results::{read_results, ResultOutcome, ResultQuery},
        SqliteSessionStore,
    },
};
use serde_json::json;

struct Rewrite;

#[async_trait]
impl Hook for Rewrite {
    async fn after_model(&self, ctx: &mut ModelHookContext) -> HookAction {
        ctx.response = Some(vec![ContentBlock::Text("revised".into())]);
        HookAction::Continue
    }
}

// Same delivery with and without a usable evidence side channel.
async fn retry_and_reopen(limits: EvidenceLimits, expect_loss: bool) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let history = Arc::new(SqliteSessionStore::open(&path).unwrap());
    let db = EvidenceStore::open(dir.path().join("attempts.db"), limits)
        .await
        .unwrap();
    let binding = db.bind(history.clone(), "s");
    let host = Arc::new(Host {
        behavior: Behavior::Retry,
        attempts: Mutex::default(),
        sent: Notify::new(),
    });
    let config = AgentConfig::builder("host", "fixture")
        .retry_policy(RetryPolicy {
            max_retries: 1,
            backoff: BackoffStrategy::Fixed(Duration::ZERO),
        })
        .build()
        .unwrap()
        .with_hook(Arc::new(Rewrite))
        .with_session_store(history.clone(), "s")
        .with_session_evidence(binding.clone());
    let (handle, mut events) =
        AgentRun::start(config, "go".into(), host.clone(), ToolRegistry::new());
    while events.recv().await.is_some() {}
    let RunOutcome::Completed { output, .. } = handle.outcome().unwrap() else {
        panic!("expected completion");
    };
    assert_eq!(output, json!("revised"));
    let address = request(&*history, "s", None, Command::Inspect)
        .await
        .unwrap()
        .address;
    let query = ResultQuery::new(address);
    let page = read_results(&*history, &query).await.unwrap();
    assert_eq!(page.results.len(), 1);
    assert!(
        matches!(&page.results[0].outcome, ResultOutcome::Completed { output, .. } if output == "revised")
    );

    let [failed, accepted] = host.attempts.lock().unwrap()[..] else {
        panic!("expected one retry")
    };
    assert_eq!(failed.run_id, accepted.run_id);
    assert_eq!(failed.step, accepted.step);
    assert_eq!((failed.ordinal, accepted.ordinal), (0, 1));
    assert_ne!(failed.attempt_id, accepted.attempt_id);
    let reader = binding.authorize_attempts().await.unwrap();
    let evidence = binding.read(None, 64).await.unwrap();
    assert!(evidence.next_cursor.is_none());
    if expect_loss {
        assert!(evidence.observed_drops > 0);
        assert!(reader.read(None, 1).await.unwrap().observed_drops > 0);
    } else {
        assert_eq!(evidence.observed_drops, 0);
        let rows = evidence.records;
        assert!(rows.iter().all(|r| r.run_id == accepted.run_id));
        for attempt in [failed, accepted] {
            assert!(rows.iter().any(|r| matches!(
                r.kind,
                K::AttemptStarted { attempt_id, ordinal, purpose, .. }
                    if attempt_id == attempt.attempt_id && r.step == attempt.step
                        && ordinal == attempt.ordinal && purpose == attempt.purpose
            )));
        }
        assert!(rows.iter().any(|r| matches!(
            r.kind, K::AdapterFailed { attempt_id, failure: AdapterFailure::Timeout }
                if attempt_id == failed.attempt_id
        )));
        assert!(!rows.iter().any(|r| matches!(
            r.kind, K::SessionEvent { attempt_id, .. } if attempt_id == failed.attempt_id
        )));
        assert!(rows.iter().any(|r| matches!(
            r.kind, K::AfterModel { attempt_id, disposition: HookDisposition::Rewritten }
                if attempt_id == accepted.attempt_id
        )));
        let reference = rows
            .iter()
            .find(|r| {
                matches!(
                    r.kind, K::SessionEvent { attempt_id, event }
                        if attempt_id == accepted.attempt_id
                            && event.kind == EvidenceEventKind::AssistantMessage
                            && event.seq < page.results[0].seq
                )
            })
            .unwrap();
        let confirmation = rows
            .iter()
            .rev()
            .find(|r| matches!(r.kind, K::SessionDurableThrough { .. }))
            .unwrap();
        assert!(binding.verify_event(reference, confirmation).await.unwrap());
        assert!(!serde_json::to_string(&rows).unwrap().contains("revised"));
    }
    binding.revoke().await.unwrap();
    assert!(reader.read(None, 1).await.is_err());
    let reopened = SqliteSessionStore::open_reader(path).await.unwrap();
    assert_eq!(read_results(&reopened, &query).await.unwrap(), page);
    assert_eq!(host.attempts.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn timeout_then_rewrite_has_one_confirmed_result() {
    retry_and_reopen(EvidenceLimits::default(), false).await;
}

#[tokio::test]
async fn lost_diagnostics_cannot_change_delivery() {
    let mut limits = EvidenceLimits::default();
    // Force oversized records to be dropped independently of writer timing.
    limits.record_bytes = 256;
    retry_and_reopen(limits, true).await;
}
