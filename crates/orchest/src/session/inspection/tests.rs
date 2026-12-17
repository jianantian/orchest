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
