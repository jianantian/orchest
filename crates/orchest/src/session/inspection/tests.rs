use super::*;
use crate::{
    model::ContentBlock,
    run::{PendingRequest, RequestKind, RequestTarget, RunId},
    session::{SessionEventKind as K, SessionLog, SessionMeta},
};
use serde_json::json;
fn start() -> K {
    K::RunStarted {
        run_id: RunId::new(),
        agent_name: "agent".into(),
    }
}
fn inspect(l: &SessionLog) -> SessionInspection {
    SessionInspection::from_events("s", &SessionMeta::new("s", "agent"), l.events().to_vec())
        .unwrap()
}
#[test]
fn execution_facts_are_scoped_and_redacted() {
    let mut l = SessionLog::new();
    let first = start();
    l.append(first.clone());
    l.append(K::StepStarted { step: 0 });
    l.append(K::AssistantMessage {
        content: ["a", "b", "c"]
            .map(|id| ContentBlock::ToolUse {
                id: id.into(),
                name: "test".into(),
                input: json!("SECRET"),
            })
            .to_vec(),
    });
    for id in ["b", "c"] {
        l.append(K::ToolDispatched {
            tool_use_id: id.into(),
            tool_name: "test".into(),
            args_summary: json!("SECRET"),
        });
    }
    l.append(K::ToolResult {
        tool_use_id: "c".into(),
        content: json!("SECRET"),
    });
    l.append(K::RequestOpened {
        request: PendingRequest {
            id: "req".to_owned().into(),
            run_id: RunId::new(),
            kind: RequestKind::new("approval"),
            payload: json!("SECRET"),
            target: RequestTarget::Run,
        },
    });
    l.append(K::Compacted { messages: vec![] });
    l.append(K::RunFailed {
        error: "SECRET".into(),
        kind: crate::events::RunFailureKind::Other,
    });
    let r = inspect(&l);
    assert_eq!(r.terminal.unwrap().kind, Outcome::Failed);
    l.append(K::StepInterrupted { step: 0 });
    let seq = l.append(first).seq;
    l.append(K::StepStarted { step: 0 });
    let r = inspect(&l);
    assert_eq!(r, inspect(&l));
    assert_eq!(r.start_seq, seq);
    assert!(r.terminal.is_none());
    assert_eq!(r.requests[0].resolved_seq, None);
    assert_eq!(
        r.calls.iter().map(|c| c.state).collect::<Vec<_>>(),
        [
            CallState::Recorded,
            CallState::Dispatched,
            CallState::Settled
        ]
    );
    assert!(!format!("{r:?}{}", serde_json::to_string(&r).unwrap()).contains("SECRET"));
}
#[test]
fn rejects_incomplete_or_foreign_prefixes() {
    use InspectionError::*;
    let mut m = SessionMeta::new("s", "agent");
    let read = |m: &SessionMeta, v| SessionInspection::from_events("s", m, v).unwrap_err();
    assert_eq!(read(&m, vec![]), EmptyLog);
    let mut l = SessionLog::new();
    let mut e = l.append(start()).clone();
    assert_eq!(read(&m, vec![e.clone(), e.clone()]), CorruptLog);
    e.seq = 2;
    assert_eq!(read(&m, vec![e]), CorruptLog);
    m.session_id = "x".into();
    assert_eq!(read(&m, l.events().to_vec()), CorruptLog);
    m.schema_version = "future".into();
    assert_eq!(read(&m, vec![]), UnsupportedSchema);
}
#[test]
fn interrupted_cost_never_becomes_free_or_double_counted() {
    use crate::budget::BudgetUsage;
    let mut l = SessionLog::new();
    l.append(start());
    let end = |step, tokens_used| K::StepEnded {
        step,
        budget_used: BudgetUsage {
            tokens_used,
            ..Default::default()
        },
    };
    for (step, n) in [(0, 10), (1, 25)] {
        l.append(K::StepStarted { step });
        l.append(end(step, n));
    }
    let step = l.append(K::StepStarted { step: 2 }).seq;
    l.append(K::AssistantMessage { content: vec![] });
    let mut r = inspect(&l);
    assert_eq!(r, inspect(&l));
    assert_eq!(r.usage.settled.as_ref().unwrap().tokens_used, 25);
    let instance = uuid::Uuid::new_v4();
    let a = AttemptUsage {
        instance,
        start_seq: 1,
        step_seq: step,
        attempt_id: uuid::Uuid::new_v4(),
        summary: false,
        usage: Default::default(),
    };
    let mut b = a.clone();
    b.attempt_id = uuid::Uuid::new_v4();
    b.summary = true;
    r.usage
        .attach(instance, 1, step, vec![a.clone(), a.clone(), b.clone()]);
    assert_eq!(r.usage.attempts.len(), 2);
    let mut conflict = a.clone();
    conflict.usage.tokens_used = 5;
    r.usage
        .attach(instance, 1, step, vec![a, conflict, b.clone()]);
    assert_eq!(r.usage.attempts, [b]);
    l.append(K::StepInterrupted { step: 2 });
    l.append(K::StepStarted { step: 2 });
    l.append(end(2, 30));
    let r = inspect(&l);
    assert!(r.usage.needs_reconciliation);
    assert_eq!(r.usage.unconfirmed_steps, [step]);
    assert!(r.usage.attempts.is_empty());
}

#[test]
fn fingerprints_compare_only_known_fields_at_active_boundary() {
    let mut l = SessionLog::new();
    l.append(start());
    let mut d = ExecutionDescription {
        model: Some("private/model".into()),
        window: Some(512),
        tools: Some([("read".into(), Some("v1".into()))].into()),
        authorization_domain: Some("/private/workspace".into()),
        policy_revision: None,
    };
    let seq = l
        .append(K::ExecutionDescribed {
            fingerprint: d.fingerprint(),
        })
        .seq;
    assert!(!serde_json::to_string(l.events())
        .unwrap()
        .contains("private"));
    assert_eq!(inspect(&l).configuration.window, Comparison::NotCompared);
    let compare = |l: &SessionLog, d: &ExecutionDescription| {
        SessionInspection::compare_events(
            "s",
            &SessionMeta::new("s", "agent"),
            l.events().to_vec(),
            Some(d),
        )
        .unwrap()
        .configuration
    };
    d.authorization_domain = Some("B".into());
    let c = compare(&l, &d);
    assert_eq!(c.source_seq, Some(seq));
    assert_eq!(c.window, Comparison::Same);
    assert_eq!(c.tools, Comparison::Same);
    assert_eq!(c.authorization_domain, Comparison::Changed);
    assert_eq!(c.policy_revision, Comparison::Unknown);
    d.tools.as_mut().unwrap().insert("read".into(), None);
    assert_eq!(compare(&l, &d).tools, Comparison::Unknown);
    d.tools.as_mut().unwrap().clear();
    assert_eq!(compare(&l, &d).tools, Comparison::Changed);
    l.append(start());
    assert_eq!(compare(&l, &d).model, Comparison::Unknown);
}
