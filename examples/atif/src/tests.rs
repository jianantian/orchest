use super::*;
use orchest::{
    model::StopReason,
    run::RunId,
    session::{
        input::{request, Command},
        SessionLog, SessionMeta,
    },
};

fn intent(id: &str) -> ContentBlock {
    ContentBlock::ToolUse {
        id: id.into(),
        name: "check".into(),
        input: json!({"secret":true}),
    }
}

fn dispatch(id: &str) -> K {
    K::ToolDispatched {
        tool_use_id: id.into(),
        tool_name: "check".into(),
        args_summary: json!("secret"),
    }
}

fn result(id: &str, content: Value) -> K {
    K::ToolResult {
        tool_use_id: id.into(),
        content,
    }
}

#[tokio::test]
async fn authorized_cut_is_repeatable_and_cannot_cross_recreation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.db");
    let db = SqliteSessionStore::open(&path).unwrap();
    let meta = SessionMeta::new("s", "test");
    db.put_meta(&meta).await.unwrap();
    let mut log = SessionLog::new();
    log.append(K::RunStarted {
        run_id: RunId::new(),
        agent_name: "secret".into(),
    });
    log.append(K::StepStarted { step: 0 });
    log.append(K::AssistantMessage {
        content: vec![
            ContentBlock::Text("secret".into()),
            intent("secret-id"),
            intent("second"),
        ],
    });
    log.append(dispatch("secret-id"));
    log.append(dispatch("second"));
    log.append(result(
        "second",
        json!({"error":{"code":"TOOL_OUTCOME_UNKNOWN"}}),
    ));
    db.append("s", log.events()).await.unwrap();
    let address = request(&db, "s", None, Command::Inspect)
        .await
        .unwrap()
        .address;
    let mut selection = Selection {
        address,
        segment: "segment".into(),
        through: 6,
        tools: vec!["check".into()],
        text: vec![],
        outputs: vec![6, 7],
    };
    let open = document(&db, &selection).await.unwrap();
    let before = read(path.clone(), &selection).await.unwrap();
    assert!(!before.to_string().contains("secret"));
    assert_eq!(
        before["facts"][4],
        json!({"seq":6,"result":"e3b2","state":"unknown"})
    );
    log.append(result("secret-id", json!("verified")));
    log.append(K::RunEnded {
        output: json!("secret"),
        stop_reason: StopReason::Other("secret".into()),
    });
    db.append("s", &log.events()[6..]).await.unwrap();
    assert_eq!(read(path.clone(), &selection).await.unwrap(), before);
    assert_eq!(
        document(&db, &selection).await.unwrap().as_jsonl(),
        open.as_jsonl()
    );
    selection.through = 8;
    let closed = document(&db, &selection).await.unwrap();
    let after = read(path.clone(), &selection).await.unwrap();
    assert_eq!(after["terminals"], json!([8]));
    assert_eq!(after["facts"][5]["result"], "e3b1");
    assert_eq!(after["facts"][5]["output"], "verified");
    assert!(!after.to_string().contains("secret"));
    selection.outputs.clear();
    selection.tools.clear();
    let minimal = document(&db, &selection).await.unwrap();
    assert!(!minimal.as_jsonl().contains("verified"));
    if let Some(folder) = std::env::var_os("ORCHEST_ATIF_TEST_DOCS") {
        for (name, doc) in [("before", open), ("after", closed), ("restricted", minimal)] {
            std::fs::write(
                std::path::Path::new(&folder).join(format!("{name}.atif.jsonl")),
                doc.as_jsonl(),
            )
            .unwrap();
        }
    }
    let restricted = read(path.clone(), &selection).await.unwrap().to_string();
    assert!(!restricted.contains("check") && !restricted.contains("verified"));
    // Optional bridge for the external validator, only for this synthetic fixture.
    if let Some(out) = std::env::var_os("ORCHEST_ATIF_TEST_SOURCE") {
        std::fs::write(out, format!("{before}\n{after}\n{restricted}\n")).unwrap();
    }
    selection.through = 9;
    assert!(document(&db, &selection).await.is_err());
    assert!(read(path.clone(), &selection).await.is_err());
    selection.through = 8;
    db.delete("s").await.unwrap();
    db.put_meta(&meta).await.unwrap();
    db.append("s", log.events()).await.unwrap();
    assert!(read(path, &selection).await.is_err());
    assert!(document(&db, &selection).await.is_err());
}

#[test]
fn reused_ids_are_local_and_ambiguous_results_are_not_attached() {
    let mut log = SessionLog::new();
    for step in 0..2 {
        log.append(K::StepStarted { step });
        log.append(K::AssistantMessage {
            content: vec![intent("x")],
        });
        log.append(dispatch("x"));
        log.append(result("x", json!("secret")));
    }
    log.append(K::StepStarted { step: 2 });
    log.append(K::AssistantMessage {
        content: vec![intent("x"), intent("x")],
    });
    log.append(dispatch("x"));
    log.append(result("x", json!("secret")));
    log.append(K::StepStarted { step: 3 });
    log.append(K::AssistantMessage {
        content: vec![intent("x")],
    });
    log.append(dispatch("x"));
    log.append(result("x", json!({"error":{"code":"TOOL_NOT_STARTED"}})));
    let selection: Selection = serde_json::from_value(json!({
        "segment":"s","through":16,"tools":["check"],
        "address":{"session_id":"s","scope":"test","instance":"00000000-0000-0000-0000-000000000001"}
    })).unwrap();
    let facts = reduce(log.events(), &selection).unwrap();
    assert_eq!(facts[2]["result"], "e2b0");
    assert_eq!(facts[5]["result"], "e6b0");
    assert_eq!(facts[7]["gap"], "unlinked_dispatch");
    assert_eq!(facts[8]["gap"], "unlinked_result");
    assert_eq!(facts[11]["gap"], "conflicting_result");
    assert!(!json!(facts).to_string().contains("secret"));
}
