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
fn result_projection_checks_tool_history_before_the_first_approval() {
    use crate::session::{
        inspection::InspectionError,
        results::{project, ResultReadError},
    };
    let (log, _) = sample();
    let mut events = log.events().to_vec();
    project(&events, |_, _, _| {}).unwrap();
    // The wait refers to a call in an earlier event. Replacing that call with
    // an unrelated message must invalidate the whole prefix.
    events[3].kind = K::AssistantMessage {
        content: vec![ContentBlock::Text("other".into())],
    };
    assert_eq!(
        project(&events, |_, _, _| {}),
        Err(ResultReadError::Inspection(InspectionError::CorruptLog))
    );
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
#[test]
fn mixed_prefix_is_idempotent() {
    let (base, mut wait) = sample();
    let mut l = SessionLog::from_events(base.events()[..3].to_vec()).unwrap();
    let calls = ["a", "b", "c", "d"].map(|id| ContentBlock::ToolUse {
        id: id.into(),
        name: "send".into(),
        input: json!({}),
    });
    l.append(K::AssistantMessage {
        content: calls.into(),
    });
    for id in ["a", "c"] {
        l.append(K::ToolDispatched {
            tool_use_id: id.into(),
            tool_name: "send".into(),
            args_summary: json!({}),
        });
    }
    l.append(K::ToolResult {
        tool_use_id: "a".into(),
        content: json!("original"),
    });
    wait.key.revision = l.next_seq();
    l.append(K::ApprovalV1 {
        fact: Fact::AwaitFirst(Box::new(wait.clone())),
    });
    for answered in [false, true] {
        if answered {
            l.append(K::ApprovalV1 {
                fact: Fact::Decision(Decision {
                    key: wait.key.clone(),
                    at_ms: 10,
                    action: Action::Approve,
                    audit: "a".into(),
                }),
            });
        }
        for _ in 0..2 {
            l = SessionLog::from_events(l.events().to_vec()).unwrap();
            assert!(!l.close_interrupted_step());
            let start = l.events().len();
            l.close_approval_peers();
            for cut in start..=l.events().len() {
                let mut partial = SessionLog::from_events(l.events()[..cut].to_vec()).unwrap();
                partial.close_approval_peers();
                // The durable prefix must be untouched. Reconstructed events
                // have fresh recording times but identical positions and facts.
                assert_eq!(&partial.events()[..cut], &l.events()[..cut]);
                assert_eq!(partial.events().len(), l.events().len());
                for (actual, expected) in partial.events()[cut..].iter().zip(&l.events()[cut..]) {
                    assert_eq!(actual.seq, expected.seq);
                    assert_eq!(actual.kind, expected.kind);
                }
                assert_eq!(partial.projection(), l.projection());
            }
            assert_eq!(l.projection().unanswered.len(), 1);
            assert_eq!(l.projection().unanswered[0].id, "b");
        }
    }
    l.append(K::ToolDispatched {
        tool_use_id: "b".into(),
        tool_name: "send".into(),
        args_summary: wait.marker(),
    });
    l.append(K::ToolResult {
        tool_use_id: "b".into(),
        content: json!("sent"),
    });
    let restored = SessionLog::from_events(l.events().to_vec()).unwrap();
    let results = &restored.messages().last().unwrap().content;
    assert_eq!(results.len(), 4);
    for (block, id) in results.iter().zip(["a", "b", "c", "d"]) {
        let ContentBlock::ToolResult {
            tool_use_id,
            content,
        } = block
        else {
            panic!()
        };
        assert_eq!(tool_use_id, id);
        match id {
            "a" => assert_eq!(content, "original"),
            "b" => assert_eq!(content, "sent"),
            "c" => assert_eq!(content["error"]["code"], "TOOL_OUTCOME_UNKNOWN"),
            _ => assert_eq!(content["error"]["code"], "TOOL_NOT_STARTED"),
        }
    }
}
