#![cfg(feature = "sqlite-session")]
mod approval_support;
use approval_support::*;
use orchest::{
    run::AgentRun,
    session::{approval::*, SessionError, SqliteSessionStore as Db},
};
use std::sync::{atomic::Ordering::SeqCst, Arc};

#[tokio::test]
async fn revalidate_before_dispatch() {
    for case in [
        "ok", "deny", "cancel", "expired", "domain", "tool", "policy", "budget", "tamper",
        "revoked", "missing",
    ] {
        let d = tempfile::tempdir().unwrap();
        let db = Arc::new(Db::open(d.path().join("db")).unwrap());
        let host = Arc::new(FakeHost::default());
        let key = host.start(db.clone(), d.path()).await;
        let before = inspect(&*db, "s", clock).await.unwrap();
        let action = match case {
            "deny" => Action::Deny,
            "cancel" => Action::Cancel,
            _ => Action::Approve,
        };
        decide(
            &*db,
            &Reply {
                key: key.clone(),
                action,
                audit: "actor".into(),
            },
            clock,
        )
        .await
        .unwrap();
        let mut cfg = host.config(db.clone(), d.path());
        assert!(matches!(
            AgentRun::continue_approval(
                cfg.clone(),
                key.clone(),
                before.observation,
                host.clone(),
                host.registry()
            )
            .await,
            Err(SessionError::StaleObservation)
        ));
        let after = inspect(&*db, "s", clock).await.unwrap();
        match case {
            "expired" => cfg.durable_approval.as_mut().unwrap().clock = || Some(100),
            "domain" => cfg.execution_description.authorization_domain = Some("new".into()),
            "policy" => cfg.execution_description.policy_revision = None,
            "tool" => cfg.execution_description.tools = None,
            "revoked" => {
                use orchest::tool::{PermissionPolicy, PermissionRule};
                cfg.runtime.permissions =
                    PermissionPolicy::new().rule(PermissionRule::deny("send"));
            }
            "missing" => {
                cfg.durable_approval.as_mut().unwrap().directory = d.path().join("missing")
            }
            "budget" => cfg.budget.max_tool_calls = Some(0),
            "tamper" => {
                let mut files = tokio::fs::read_dir(d.path()).await.unwrap();
                while let Some(f) = files.next_entry().await.unwrap() {
                    if uuid::Uuid::parse_str(&f.file_name().to_string_lossy()).is_ok() {
                        tokio::fs::write(f.path(), "{}").await.unwrap()
                    }
                }
            }
            _ => (),
        }
        let (h, mut events) =
            AgentRun::continue_approval(cfg, key, after.observation, host.clone(), host.registry())
                .await
                .unwrap();
        let mut starts = 0;
        while let Some(e) = events.recv().await {
            if matches!(e, orchest::events::RuntimeEvent::ToolCallStarted { .. }) {
                starts += 1;
            }
        }
        assert_eq!(starts, usize::from(case == "ok"), "{case}");
        h.wait().await;
        let end = inspect(&*db, "s", clock).await.unwrap();
        let v = &end.approvals[0];
        assert_eq!(host.hook.load(SeqCst), 1);
        assert_eq!(v.dispatch.is_some(), case == "ok", "{case}");
        assert_eq!(
            v.result.is_some(),
            !matches!(case, "tamper" | "missing"),
            "{case}"
        );
        let calls = host.calls.lock().unwrap();
        if case == "ok" {
            assert_eq!(
                *calls,
                vec![serde_json::json!({"value":"effective-secret"})]
            );
        } else {
            assert!(calls.is_empty(), "{case}")
        }
    }
}

#[tokio::test]
async fn direct_completion_after_approval_requires_no_closed_peers() {
    use orchest::{
        model::StopReason,
        run::RunOutcome,
        session::{SessionEventKind, SessionStore},
    };
    for multiple in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let db = Arc::new(Db::open(directory.path().join("db")).unwrap());
        let host = Arc::new(FakeHost {
            multiple,
            complete: true,
            ..Default::default()
        });
        let key = host.start(db.clone(), directory.path()).await;
        assert!(host.calls.lock().unwrap().is_empty());
        decide(
            &*db,
            &Reply {
                key: key.clone(),
                action: Action::Approve,
                audit: "actor".into(),
            },
            clock,
        )
        .await
        .unwrap();
        let observation = inspect(&*db, "s", clock).await.unwrap().observation;
        let (handle, mut events) = AgentRun::continue_approval(
            host.config(db.clone(), directory.path()),
            key,
            observation,
            host.clone(),
            host.registry(),
        )
        .await
        .unwrap();
        while events.recv().await.is_some() {}
        let expected = if multiple { "done" } else { "confirmed" };
        assert!(
            matches!(handle.outcome().unwrap(), RunOutcome::Completed{output, stop_reason: StopReason::EndTurn} if output==expected)
        );
        assert_eq!(host.calls.lock().unwrap().len(), 1);
        assert_eq!(
            host.messages.lock().unwrap().len(),
            if multiple { 2 } else { 1 }
        );
        let log = db.read("s", 1).await.unwrap();
        assert_eq!(
            log.iter()
                .filter(|e| matches!(e.kind, SessionEventKind::ToolResult { .. }))
                .count(),
            if multiple { 2 } else { 1 }
        );
    }
}
