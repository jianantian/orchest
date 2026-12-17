use super::*;
use crate::{
    model::ContentBlock,
    session::{
        input::{Address, Fact as Input},
        inspection::ExecutionDescription,
        SessionEventKind as K, SessionLog,
    },
};
use serde_json::json;
pub(super) fn sample() -> (SessionLog, Wait) {
    let mut l = SessionLog::new();
    l.append(K::RunStarted {
        run_id: Default::default(),
        agent_name: "a".into(),
    });
    l.append(K::InputV1 { fact: Input::Start });
    l.append(K::StepStarted { step: 0 });
    l.append(K::AssistantMessage {
        content: vec![ContentBlock::ToolUse {
            id: "b".into(),
            name: "send".into(),
            input: json!({}),
        }],
    });
    let w = Wait {
        key: Key {
            address: Address {
                scope: "s".into(),
                session_id: "id".into(),
                instance: uuid::Uuid::new_v4(),
            },
            request: "req".into(),
            revision: l.next_seq(),
        },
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
    l.append(K::ApprovalV1 {
        fact: Fact::AwaitFirst(Box::new(w.clone())),
    });
    (l, w)
}
#[test]
fn prefixes() {
    let (mut l, w) = sample();
    let decision = K::ApprovalV1 {
        fact: Fact::Decision(Decision {
            key: w.key.clone(),
            at_ms: 1,
            action: Action::Approve,
            audit: "audit".into(),
        }),
    };
    let marker = K::ToolDispatched {
        tool_use_id: "b".into(),
        tool_name: "send".into(),
        args_summary: w.marker(),
    };
    for kind in [
        decision.clone(),
        marker.clone(),
        K::ToolResult {
            tool_use_id: "b".into(),
            content: json!("ok"),
        },
    ] {
        l.append(kind);
        let events = serde_json::from_value(json!(l.events())).unwrap();
        assert_eq!(
            SessionLog::from_events(events).unwrap().projection(),
            l.projection()
        );
    }
    for kind in [decision, marker] {
        let (mut bad, _) = sample();
        bad.append(kind);
        assert!(SessionLog::from_events(bad.events().to_vec()).is_err());
    }
}
#[test]
fn inspection_is_conservative() {
    let (mut l, w) = sample();
    let r = l.projection().approvals.current().unwrap();
    assert_eq!(r.view(false, Some(1)).stage, Stage::Unconfirmed);
    assert_eq!(r.view(true, None).stage, Stage::Unconfirmed);
    assert_eq!(r.view(true, Some(99)).stage, Stage::Waiting);
    assert_eq!(r.view(true, Some(100)).stage, Stage::Expired);
    let view = json!(r.view(true, Some(1))).to_string();
    assert!(!view.contains("secret") && !view.contains(&w.reference.to_string()));
    l.append(K::ApprovalV1 {
        fact: Fact::Decision(Decision {
            key: w.key.clone(),
            at_ms: 1,
            action: Action::Approve,
            audit: "audit".into(),
        }),
    });
    assert_eq!(
        l.projection()
            .approvals
            .current()
            .unwrap()
            .view(true, Some(2))
            .stage,
        Stage::Revalidate
    );
    l.append(K::ToolDispatched {
        tool_use_id: "b".into(),
        tool_name: "send".into(),
        args_summary: w.marker(),
    });
    assert_eq!(
        l.projection()
            .approvals
            .current()
            .unwrap()
            .view(true, Some(2))
            .stage,
        Stage::Unknown
    );
}
