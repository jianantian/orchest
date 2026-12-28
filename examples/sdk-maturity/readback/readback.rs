//! Assertion-based consumer for a disposable SQLite database created by measure.py.
mod foreground;
use orchest::{
    model::{ContentBlock, StopReason},
    run::RunId,
    session::{
        input::{request, Command, Fact},
        results::{read_results, CommittedResults, ResultOutcome, ResultQuery, ResultReadError},
        Address, SessionEvent, SessionEventKind as K, SessionMeta, SessionProjection, SessionStore,
        SqliteSessionStore as Store,
    },
};
use serde_json::json;
use std::{collections::BTreeSet, fs, path::Path, time::Instant};

const DB: &str = "fixture.sqlite";
const ID: &str = "synthetic";
const WIDTH: u64 = 8;
const SAMPLES: u64 = 20;

// Each transaction ends at a known terminal. Output stays small as tool history grows.
fn turn(n: u64, bytes: usize) -> Vec<SessionEvent> {
    let id = format!("call-{n}");
    let text = format!("answer-{n}");
    let events = [
        K::RunStarted {
            run_id: RunId::new(),
            agent_name: "test".into(),
        },
        K::InputV1 { fact: Fact::Start },
        K::UserMessage {
            content: vec![ContentBlock::Text("lookup".into())],
        },
        K::AssistantMessage {
            content: vec![ContentBlock::ToolUse {
                id: id.clone(),
                name: "lookup".into(),
                input: json!({}),
            }],
        },
        K::ToolDispatched {
            tool_use_id: id.clone(),
            tool_name: "lookup".into(),
            args_summary: json!({}),
        },
        K::ToolResult {
            tool_use_id: id,
            content: "x".repeat(bytes).into(),
        },
        K::AssistantMessage {
            content: vec![ContentBlock::Text(text.clone())],
        },
        K::RunEnded {
            output: text.into(),
            stop_reason: StopReason::EndTurn,
        },
    ];
    assert_eq!(events.len() as u64, WIDTH);
    events
        .into_iter()
        .enumerate()
        .map(|(i, kind)| {
            let seq = (n - 1) * WIDTH + i as u64 + 1;
            SessionEvent {
                seq,
                timestamp_ms: seq,
                kind,
            }
        })
        .collect()
}

async fn seed(turns: u64, bytes: usize, steps: bool) {
    assert!(!Path::new(DB).exists());
    let start = Instant::now();
    let store = Store::open(DB).unwrap();
    let _lease = store.acquire_writer(ID).await.unwrap().unwrap();
    store.put_meta(&SessionMeta::new(ID, "test")).await.unwrap();
    let mut writes = Vec::new();
    let mut event_bytes = 0;
    for n in 1..=turns {
        let batch = if steps {
            foreground::turn_with_steps(n, bytes)
        } else {
            turn(n, bytes)
        };
        let before = Instant::now();
        store.append(ID, &batch).await.unwrap();
        if n > turns - SAMPLES {
            writes.push(before.elapsed().as_micros());
        }
        // Logical size only. Keep this serialization outside the append timer.
        for event in &batch {
            event_bytes += serde_json::to_vec(event).unwrap().len();
        }
    }
    store.flush(ID).await.unwrap();
    let elapsed = start.elapsed().as_micros();
    let address = request(&store, ID, None, Command::Inspect)
        .await
        .unwrap()
        .address;
    fs::write("address.json", serde_json::to_vec(&address).unwrap()).unwrap();
    println!(
        "{}",
        json!({"setup_us":elapsed, "append_us":writes, "event_bytes":event_bytes})
    );
}

async fn timed(reader: &Store, q: &ResultQuery) -> (CommittedResults, u128) {
    let start = Instant::now();
    let page = read_results(reader, q).await.unwrap();
    let us = start.elapsed().as_micros();
    assert_eq!(page.address, q.address);
    let end = page.through;
    assert!(end >= q.after);
    assert_eq!(end % WIDTH, 0, "partial transaction");
    if let Some(through) = q.through {
        assert_eq!(end, through);
    }
    assert_eq!(page.results.len() as u64, end / WIDTH - q.after / WIDTH);
    for (i, r) in page.results.iter().enumerate() {
        let n = q.after / WIDTH + i as u64 + 1;
        let seq = n * WIDTH;
        assert_eq!(r.seq, seq);
        assert_eq!(r.start_seq, seq - WIDTH + 1);
        assert_eq!(r.work_seq, Some(seq - WIDTH + 2));
        assert_eq!(
            r.outcome,
            ResultOutcome::Completed {
                output: format!("answer-{n}").into(),
                stop_reason: StopReason::EndTurn
            }
        );
    }
    (page, us)
}

// Diagnose the cost of a full restore separately from the public result path.
// Never deliver from these unverified snapshots.
async fn profile(reader: &Store, turns: u64, restore: bool) {
    let mut snapshots = vec![];
    let mut drops = vec![];
    let mut projections = vec![];
    let mut releases = vec![];
    for i in 0..=SAMPLES {
        let start = Instant::now();
        let snapshot = reader.input_snapshot(ID).await.unwrap();
        let read = start.elapsed().as_micros();
        assert_eq!(snapshot.durable_seq, Some(turns * WIDTH));
        assert_eq!(snapshot.events.len() as u64, turns * WIDTH);
        if restore {
            let start = Instant::now();
            let projection = SessionProjection::from_events(&snapshot.events);
            let build = start.elapsed().as_micros();
            assert_eq!(projection.messages.len() as u64, turns * 4);
            let start = Instant::now();
            drop(projection);
            let release = start.elapsed().as_micros();
            if i > 0 {
                projections.push(build);
                releases.push(release);
            }
        }
        let start = Instant::now();
        drop(snapshot);
        let release = start.elapsed().as_micros();
        if i > 0 {
            snapshots.push(read);
            drops.push(release);
        }
    }
    let mut row = json!({"snapshot_us":snapshots, "drop_snapshot_us":drops});
    if restore {
        row["project_us"] = json!(projections);
        row["drop_projection_us"] = json!(releases);
    }
    println!("{row}");
}

async fn serial(reader: &Store, mut q: ResultQuery, mode: &str, end: u64) {
    q.after = match mode {
        "empty" => end,
        "last" => end - 1,
        "all" => 0,
        "catchup" | "split" => end - 10 * WIDTH,
        _ => panic!("unknown query"),
    };
    // Same ten terminals, either one page or ten adjacent pages.
    let pages = if mode == "split" { 10 } else { 1 };
    let start = q.after;
    let stride = (end - start) / pages;
    let mut samples = Vec::new();
    let mut returned = 0;
    let mut first_us = 0;
    for sample in 0..=SAMPLES {
        let mut total = 0;
        for i in 0..pages {
            q.after = start + i * stride;
            q.through = Some(q.after + stride);
            let (page, us) = timed(reader, &q).await;
            if sample == 0 {
                returned += serde_json::to_vec(&page).unwrap().len();
            }
            total += us;
        }
        if sample == 0 {
            first_us = total;
        } else {
            samples.push(total);
        }
    }
    println!(
        "{}",
        json!({"first_us":first_us, "read_us":samples, "page_bytes":returned, "pages":pages})
    );
}

async fn race(reader: &Store, mut fixed: ResultQuery, turns: u64, bytes: usize) {
    let writer = Store::open(DB).unwrap();
    let _lease = writer.acquire_writer(ID).await.unwrap().unwrap();
    let other = Store::open_reader(DB.into()).await.unwrap();
    let mut moving = fixed.clone();
    moving.after = turns * WIDTH;
    fixed.after = moving.after - 1;
    fixed.through = Some(moving.after);
    let original = timed(reader, &fixed).await.0;
    let mut delivered = BTreeSet::new();
    let mut reads = vec![];
    let mut follows = vec![];
    let mut writes = vec![];
    let mut seen_new = 0;
    for n in turns + 1..=turns + SAMPLES {
        let batch = turn(n, bytes);
        let write = async {
            let start = Instant::now();
            writer.append(ID, &batch).await.unwrap();
            start.elapsed().as_micros()
        };
        // Different connections. No assumption about which SQLite snapshot wins.
        let ((saved, r), (page, f), w) =
            tokio::join!(timed(reader, &fixed), timed(&other, &moving), write);
        assert_eq!(saved, original);
        assert!(page.through == (n - 1) * WIDTH || page.through == n * WIDTH);
        seen_new += usize::from(page.through == n * WIDTH);
        for item in page.results {
            assert!(delivered.insert(item.seq));
        }
        moving.after = page.through;
        reads.push(r);
        follows.push(f);
        writes.push(w);
    }
    let tail = timed(&other, &moving).await.0;
    assert_eq!(tail.through, (turns + SAMPLES) * WIDTH);
    for item in tail.results {
        assert!(delivered.insert(item.seq));
    }
    assert_eq!(delivered.len() as u64, SAMPLES);
    moving.through = Some(tail.through + 1);
    assert!(matches!(
        read_results(reader, &moving).await,
        Err(ResultReadError::Unconfirmed)
    ));

    // Host saved the last delivery but stopped before advancing its checkpoint.
    let checkpoint = (moving.address, tail.through - WIDTH, delivered);
    fs::write("checkpoint.json", serde_json::to_vec(&checkpoint).unwrap()).unwrap();
    println!(
        "{}",
        json!({"fixed_us":reads,"follow_us":follows,"append_us":writes,
                          "post_commit_views":seen_new})
    );
}

async fn restart(reader: &Store, q: ResultQuery, turns: u64, bytes: usize) {
    let (address, after, mut delivered): (Address, u64, BTreeSet<u64>) =
        serde_json::from_slice(&fs::read("checkpoint.json").unwrap()).unwrap();
    assert_eq!(address, q.address);
    let writer = Store::open(DB).unwrap();
    let n = turns + SAMPLES + 1;
    {
        let _lease = writer.acquire_writer(ID).await.unwrap().unwrap();
        writer.append(ID, &turn(n, bytes)).await.unwrap();
    }
    let mut follow = q.clone();
    follow.after = after;
    let page = timed(reader, &follow).await.0;
    assert_eq!(page.through, n * WIDTH);
    assert_eq!(page.results.len(), 2);
    assert!(!delivered.insert(page.results[0].seq));
    assert!(delivered.insert(page.results[1].seq));
    assert!(delivered.into_iter().eq((turns + 1..=n).map(|i| i * WIDTH)));
    follow.after = page.through;
    assert!(timed(reader, &follow).await.0.results.is_empty());

    // Only the private fixture created by this invocation is replaced.
    writer.delete(ID).await.unwrap();
    let _lease = writer.acquire_writer(ID).await.unwrap().unwrap();
    writer
        .put_meta(&SessionMeta::new(ID, "test"))
        .await
        .unwrap();
    writer.append(ID, &turn(1, bytes)).await.unwrap();
    assert!(matches!(
        read_results(reader, &q).await,
        Err(ResultReadError::Stale)
    ));
    let fresh = request(reader, ID, None, Command::Inspect)
        .await
        .unwrap()
        .address;
    assert_ne!(fresh.instance, q.address.instance);
    assert_eq!(
        timed(reader, &ResultQuery::new(fresh)).await.0.through,
        WIDTH
    );
    println!("{}", json!({"replayed":1,"new":1,"stale_rejected":true}));
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let mode = args[1].as_str();
    let turns = args[2].parse().unwrap();
    let bytes = args[3].parse().unwrap();
    if matches!(mode, "seed" | "history") {
        return seed(turns, bytes, mode == "history").await;
    }
    let address = serde_json::from_slice(&fs::read("address.json").unwrap()).unwrap();
    let q = ResultQuery::new(address);
    if let Some((phase, policy)) = mode.split_once('-') {
        return tokio::time::timeout(
            std::time::Duration::from_secs(60),
            foreground::run(phase, policy, turns, q),
        )
        .await
        .expect("foreground operation timed out");
    }
    let reader = Store::open_reader(DB.into()).await.unwrap();
    match mode {
        "snapshot" | "restore" => profile(&reader, turns, mode == "restore").await,
        "first" => serial(&reader, q, "last", WIDTH).await,
        "race" => race(&reader, q, turns, bytes).await,
        "restart" => restart(&reader, q, turns, bytes).await,
        _ => serial(&reader, q, mode, turns * WIDTH).await,
    }
}
