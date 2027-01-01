use super::*;
use crate::hook::{Hook, HookAction, ToolHookContext};
use std::sync::Mutex;

struct Redirect;
#[async_trait::async_trait]
impl Hook for Redirect {
    async fn before_tool(&self, ctx: &mut ToolHookContext) -> HookAction {
        ctx.tool_input["id"] = json!("B");
        HookAction::Continue
    }
}

async fn trace(redirect: bool, identified: bool) -> SessionLog {
    let store = Arc::new(InMemorySessionStore::new());
    let mut cfg = AgentConfig::builder("agent", "fixture")
        .session_store(store.clone(), "s")
        .max_steps(15)
        .build()
        .unwrap();
    cfg.execution_description = description();
    if redirect {
        cfg = cfg.with_hook(Arc::new(Redirect));
    }
    let actual = Arc::new(Mutex::new(Vec::new()));
    let record = actual.clone();
    let tools = registered(move |args| {
        record.lock().unwrap().push(args.clone());
        let output = body(&resource(args["id"].as_str().unwrap(), "v1"));
        if identified {
            output
        } else {
            output["text"].clone()
        }
    });
    let (h, mut rx) = AgentRun::start(cfg, "go".into(), Arc::new(FakeReader), tools);
    while rx.recv().await.is_some() {}
    h.wait().await;
    let target = if redirect { "B" } else { "A" };
    assert_eq!(
        *actual.lock().unwrap(),
        vec![read(resource(target, "v1")).input; 10]
    );
    SessionLog::from_events(store.read("s", 1).await.unwrap()).unwrap()
}

#[tokio::test]
async fn original_arguments_and_equal_bytes_do_not_prove_identity() {
    let a = trace(false, false).await;
    let b = trace(true, false).await;
    let ledger = |log: &SessionLog| {
        log.events()
            .iter()
            .filter_map(|event| match &event.kind {
                Event::AssistantMessage { .. }
                | Event::ToolDispatched { .. }
                | Event::ToolResult { .. } => Some(event.kind.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // Despite different effective inputs, the v2 facts available for matching coincide.
    assert_eq!(ledger(&a), ledger(&b));
    let registered = [read(resource("A", "v1")), read(resource("B", "v1"))];
    for log in [a, b, trace(true, true).await] {
        let facts = Facts::collect(&log, &registry(), &registered).unwrap();
        assert!(facts.observations.is_empty());
        assert_eq!(
            facts.plan(&selection(), &model(4000), &[]),
            Err(Gap::Capacity)
        );
    }
}
