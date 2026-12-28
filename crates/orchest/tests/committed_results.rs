#![cfg(feature = "sqlite-session")]
use orchest::{
    events::RunFailureKind,
    model::{ContentBlock, Role, StopReason},
    run::{CancelReason, RunId},
    session::{
        input::{request, Command, Fact, Mode, Submission},
        results::{read_results, ResultOutcome, ResultQuery, ResultReadError},
        SessionEventKind as K, SessionLog, SessionMeta, SessionStore, SqliteSessionStore,
    },
};
use serde_json::{json, Value};
use std::path::Path;

async fn fixture(path: &Path) -> (SqliteSessionStore, ResultQuery) {
    let store = SqliteSessionStore::open(path).unwrap();
    store
        .put_meta(&SessionMeta::new("s", "agent"))
        .await
        .unwrap();
    let mut log = SessionLog::new();
    let start = K::RunStarted {
        run_id: RunId::new(),
        agent_name: "agent".into(),
    };
    log.append(start.clone());
    log.append(K::InputV1 { fact: Fact::Start });
    let submit = |id: &str| {
        let input = Submission {
            id: id.into(),
            mode: Mode::FollowUp,
            role: Role::User,
            content: vec![ContentBlock::Text("PRIVATE".into())],
        };
        K::InputV1 {
            fact: Fact::Accepted {
                checksum: input.checksum().unwrap(),
                input,
            },
        }
    };
    log.append(submit("b"));
    log.append(K::RunEnded {
        output: json!("A"),
        stop_reason: StopReason::EndTurn,
    });
    log.append(K::InputV1 {
        fact: Fact::Included {
            id: "b".into(),
            step: 1,
        },
    });
    log.append(K::RunEnded {
        output: json!({"answer":"B","__proto__":{"test":true},"ids":[u64::MAX,i64::MIN]}),
        stop_reason: StopReason::MaxTokens,
    });
    log.append(submit("withdrawn"));
    log.append(K::InputV1 {
        fact: Fact::Withdrawn {
            id: "withdrawn".into(),
        },
    });
    log.append(start.clone());
    log.append(K::RunFailed {
        error: "PRIVATE".into(),
        kind: RunFailureKind::MaxStepsReached,
    });
    log.append(start);
    log.append(K::RunAborted {
        reason: Some("PRIVATE".into()),
        cancel_reason: Some(CancelReason::Timeout),
    });
    store.append("s", log.events()).await.unwrap();
    store.flush("s").await.unwrap();
    let address = request(&store, "s", None, Command::Inspect)
        .await
        .unwrap()
        .address;
    (store, ResultQuery::new(address))
}

#[tokio::test]
async fn incremental_reads_do_not_lock_write_or_confuse_work_and_launch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let (store, mut q) = fixture(&path).await;
    let before = store.read("s", 1).await.unwrap();
    let lease = store.acquire_writer("s").await.unwrap().unwrap();
    let reader = SqliteSessionStore::open_reader(path.clone()).await.unwrap();
    q.through = Some(4);
    let first = read_results(&reader, &q).await.unwrap();
    assert_eq!(first.results.len(), 1);
    assert_eq!(first.results[0].work_seq, Some(2));
    q.after = first.through;
    q.through = Some(8);
    let next = read_results(&reader, &q).await.unwrap();
    assert_eq!(read_results(&reader, &q).await.unwrap(), next);
    assert_eq!(next.results.len(), 1);
    let withdrawn = request(
        &reader,
        "s",
        Some(&q.address),
        Command::Query("withdrawn".into()),
    )
    .await
    .unwrap()
    .status
    .unwrap();
    assert_eq!(withdrawn.terminal, Some(next.through));
    assert_ne!(withdrawn.terminal, Some(next.results[0].seq));
    let b = &next.results[0];
    assert_eq!((b.start_seq, b.seq, b.work_seq), (1, 6, Some(5)));
    let status = request(&reader, "s", Some(&q.address), Command::Query("b".into()))
        .await
        .unwrap()
        .status
        .unwrap();
    assert_eq!((status.work, status.terminal), (b.work_seq, Some(b.seq)));
    q.after = next.through;
    assert!(read_results(&reader, &q).await.unwrap().results.is_empty());
    q.through = None;
    let rest = read_results(&reader, &q).await.unwrap();
    assert_eq!(rest.results.len(), 2);
    assert!(rest.results.iter().all(|r| r.work_seq.is_none()));
    assert!(matches!(
        rest.results[0].outcome,
        ResultOutcome::Failed {
            failure_kind: RunFailureKind::MaxStepsReached
        }
    ));
    assert!(matches!(
        rest.results[1].outcome,
        ResultOutcome::Aborted {
            cancel_reason: Some(CancelReason::Timeout)
        }
    ));
    assert!(!serde_json::to_string(&rest).unwrap().contains("PRIVATE"));
    assert_eq!(store.read("s", 1).await.unwrap(), before);
    drop(lease);
    store.delete("s").await.unwrap();
    let (_replacement, new) = fixture(&path).await;
    assert_ne!(q.address, new.address);
    assert_eq!(read_results(&reader, &q).await, Err(ResultReadError::Stale));
}

#[tokio::test]
async fn cancellation_keeps_its_work_across_a_checkpoint_and_a_new_launch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let store = SqliteSessionStore::open(&path).unwrap();
    store.put_meta(&SessionMeta::new("s", "a")).await.unwrap();
    let mut log = SessionLog::new();
    let launch = || K::RunStarted {
        run_id: RunId::new(),
        agent_name: "a".into(),
    };
    log.append(launch());
    log.append(K::InputV1 { fact: Fact::Start });
    log.append(K::UserMessage {
        content: vec![ContentBlock::Text("private".into())],
    });
    store.append("s", log.events()).await.unwrap();
    let address = request(&store, "s", None, Command::Inspect)
        .await
        .unwrap()
        .address;
    let mut q = ResultQuery::new(address);
    let pending = read_results(&store, &q).await.unwrap();
    assert!(pending.results.is_empty());
    assert_eq!(pending.through, 3);
    log.append(launch());
    log.append(K::RunAborted {
        reason: Some("private".into()),
        cancel_reason: Some(CancelReason::User),
    });
    log.append(launch());
    log.append(K::InputV1 { fact: Fact::Start });
    log.append(K::RunEnded {
        output: json!("fresh"),
        stop_reason: StopReason::EndTurn,
    });
    store.append("s", &log.events()[3..]).await.unwrap();
    drop(store);
    let reader = SqliteSessionStore::open_reader(path).await.unwrap();
    q.after = pending.through;
    let page = read_results(&reader, &q).await.unwrap();
    assert_eq!(page.results.len(), 2);
    let cancelled = &page.results[0];
    assert_eq!(
        (cancelled.seq, cancelled.start_seq, cancelled.work_seq),
        (5, 4, Some(2))
    );
    assert_eq!(
        cancelled.outcome,
        ResultOutcome::Aborted {
            cancel_reason: Some(CancelReason::User)
        }
    );
    let fresh = &page.results[1];
    assert_eq!(
        (fresh.seq, fresh.start_seq, fresh.work_seq),
        (8, 6, Some(7))
    );
    assert_eq!(
        fresh.outcome,
        ResultOutcome::Completed {
            output: json!("fresh"),
            stop_reason: StopReason::EndTurn
        }
    );
    assert!(!serde_json::to_string(&page).unwrap().contains("private"));
}

#[tokio::test]
async fn a_small_range_still_rejects_malformed_sqlite_rows_outside_it() {
    use orchest::session::inspection::InspectionError;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let (store, mut q) = fixture(&path).await;
    q.through = Some(4);
    assert_eq!(read_results(&store, &q).await.unwrap().results.len(), 1);
    let sql = rusqlite::Connection::open(&path).unwrap();
    for invalid in ["'{'", "cast(x'FF' as text)", "cast('{}' as blob)"] {
        let update = format!("UPDATE session_events SET event_json={invalid} WHERE seq=12");
        assert_eq!(sql.execute(&update, []).unwrap(), 1);
        assert_eq!(
            read_results(&store, &q).await,
            Err(ResultReadError::Inspection(InspectionError::CorruptLog))
        );
    }
}

#[tokio::test]
#[ignore = "requires installed Python and Node packages"]
async fn cross_language_results() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let (store, mut q) = fixture(&path).await;
    let mut cases = Vec::new();
    for (after, through) in [
        (0, None),
        (0, Some(4)),
        (4, Some(8)),
        (6, Some(8)),
        (8, None),
        (12, None),
        (0, Some(0)),
        (13, None),
        (0, Some(13)),
        (9, Some(1)),
    ] {
        q.after = after;
        q.through = through;
        let expected = match read_results(&store, &q).await {
            Ok(page) => {
                let mut v = json!(page);
                v["kind"] = json!("page");
                v
            }
            Err(error) => json!({"kind":"error","error":error}),
        };
        cases.push(json!([q, expected]));
    }
    q.address.scope.push('x');
    q.after = 0;
    q.through = None;
    assert_eq!(read_results(&store, &q).await, Err(ResultReadError::Stale));
    cases.push(json!([q,{"kind":"error","error":"stale"}]));
    drop(store);
    let input = dir.path().join("cases.json");
    std::fs::write(&input, serde_json::to_vec(&cases).unwrap()).unwrap();
    let python = std::env::var("ORCHEST_TEST_PYTHON").unwrap();
    for (program, flag, script) in [(python.as_str(), "-c", PYTHON), ("node", "-e", NODE)] {
        let output = std::process::Command::new(program)
            .args([flag, script])
            .arg(&path)
            .arg(&input)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            json!(cases.len())
        );
    }
    assert!(!path.with_extension("missing").exists());
}

const PYTHON: &str = r#"
import asyncio, json, sys
from orchest import read_results
async def check():
    cfg = dict(session_id='s',sqlite_path=sys.argv[1])
    with open(sys.argv[2]) as f:
        cases = json.load(f)
    for query, expected in cases:
        actual = await read_results(cfg,query)
        assert actual == expected, (actual,expected)
    addr = cases[0][0]['address']
    assert await read_results(cfg,dict(address=addr)) == cases[0][1]
    assert await read_results(dict(cfg,session_id='other'), dict(address=addr)) == {'kind':'error','error':'stale'}
    assert await read_results(cfg,{}) == {'kind':'error','error':'invalid'}
    cfg['sqlite_path'] += '.missing'
    assert await read_results(cfg,dict(address=addr)) == {'kind':'error','error':'storage_missing'}
    print(len(cases))
asyncio.run(check())
"#;

const NODE: &str = r#"
const {readResults}=require(process.env.ORCHEST_TEST_NODE)
const assert=require('node:assert/strict')
async function check(){
  const cfg={sessionId:'s',sqlitePath:process.argv[1]}
  const cases=JSON.parse(require('node:fs').readFileSync(process.argv[2],'utf8'))
  for (const [query,expected] of cases) {
    // Parsing the Rust fixture as JS numbers would already round the IDs.
    for (const record of expected.results ?? []) {
      const body=record.outcome.output
      if(body?.answer==='B') body.ids=['18446744073709551615','-9223372036854775808']
    }
    assert.deepEqual(await readResults(cfg,query),expected)
  }
  const {address}=cases[0][0]
  assert.deepEqual(await readResults(cfg,{address}),cases[0][1])
  assert.deepEqual(await readResults(cfg,{address,after:'4',through:'8'}),cases[2][1])
  assert.deepEqual(await readResults(cfg,{address,after:2**54}),{kind:'error',error:'invalid'})
  assert.deepEqual(await readResults({...cfg,sessionId:'other'},{address}),{kind:'error',error:'stale'})
  assert.deepEqual(await readResults(cfg,{}),{kind:'error',error:'invalid'})
  cfg.sqlitePath+='.missing'
  assert.deepEqual(await readResults(cfg,{address}),{kind:'error',error:'storage_missing'})
  console.log(cases.length)
}
check().catch(e=>{console.error(e);process.exitCode=1})
"#;
