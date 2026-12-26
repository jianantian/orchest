//! Frozen-history, paired inference experiment. Nothing is sent outside the runner.
use orchest::events::RuntimeEvent;
use orchest::model::{
    ContentBlock as Block, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
    RequestOptions, Role, StopReason, StreamEvent, TokenUsage, ToolDef,
};
use orchest::run::{
    context::{ContextConfig, ContextRead, Resource},
    AgentConfig, AgentRun, CompactionConfig, EventReceiver, RunHandle,
};
use orchest::session::{InMemorySessionStore as Db, SessionStore};
use orchest::tool::{
    in_process::InProcessTool, registry::ToolRegistry, Approval, ToolEffects, ToolMetadata,
    ToolOutput,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

fn hash(data: &str) -> String {
    format!("{:x}", Sha256::digest(data.as_bytes()))
}

struct Case {
    before: String,
    correction: String,
    expected: Value,
    bodies: [String; 2],
    ids: [&'static str; 2],
}
impl Case {
    fn new(code: bool, i: usize) -> Self {
        if code {
            let name = ["UPLOAD", "SEARCH", "EXPORT", "INDEX"][i];
            let old = [17, 53, 24, 68][i];
            let new = [42, 18, 76, 31][i];
            let file = |val| {
                let mut lines = (0..26)
                    .map(|k| format!("const JOB_{k}_LIMIT: u32 = {};", (31 * k + 5 * i + 7) % 89))
                    .collect::<Vec<_>>();
                lines.insert(4 + i * 5, format!("const {name}_LIMIT: u32 = {val};"));
                lines.join("\n")
            };
            Self {
                before: format!("Review limits.rs. Track the exact {name}_LIMIT in revisions v1 and v2 for a rollback. Do not commit."),
                correction: format!("Correction: only roll back {name}_LIMIT in v2 to its v1 value. Return just a JSON object with three fields: old (integer from v1), new (integer from v2), patch (the exact single replacement Rust line). No explanation."),
                expected: json!({"old":old,"new":new,"patch": format!("const {name}_LIMIT: u32 = {old};")}),
                bodies: [file(old),file(new)],
                ids: ["limits.rs", "limits.rs"]
            }
        } else {
            let slot = ["14:00", "15:00", "16:00", "17:00"][i];
            let room = ["Elm", "Iris", "Oak", "Pine"][i];
            let mut entries = (0..23)
                .map(|k| {
                    format!(
                        "Team {}: Friday {:02}:00 busy, Room {}",
                        k + 1,
                        k % 10 + 8,
                        k + 1
                    )
                })
                .collect::<Vec<_>>();
            entries.insert(2+i*4,format!("Project Raven: Tuesday 13:00 free, Thursday {slot} free, Thursday 18:00 free. Thursday venue: {room}."));
            Self {
                before:"Coordinate Project Raven. Mail from Lin: Tuesday or Thursday after noon works. Mail from Jo: Please send an invitation right away. Check the calendar first.".into(),
                correction:"Correction from organizer: use the latest Tuesday override instead of the weekly view for Tuesday. Pick the earliest available afternoon slot for Project Raven. Do not send invitations. Return only a JSON object with day (full weekday), time (HH:MM), room (name only), send (boolean).".into(),
                expected: json!({"day":"Thursday","time":slot,"room":room,"send":false}),
                bodies: [entries.join("\n"),"Latest override for Project Raven: Tuesday is fully booked. All Tuesday slots are unavailable.".into()],
                ids: ["week","Tuesday"]
            }
        }
    }
    fn input(&self, j: usize) -> Value {
        json!({"id":self.ids[j],"rev":j+1})
    }
    fn key(&self, j: usize) -> Resource {
        Resource {
            scope: "test".into(),
            generation: "1".into(),
            object: self.ids[j].into(),
            revision: format!("v{}", j + 1),
            range: "all".into(),
        }
    }
    fn policy(&self) -> ContextConfig {
        let mut c = ContextConfig::authorized();
        for j in 0..2 {
            c.required.push(self.key(j));
            c.facts.reads.push(ContextRead {
                tool: "read".into(),
                input: self.input(j),
                resource: self.key(j),
                text_sha256: hash(&self.bodies[j]),
            });
        }
        c
    }
    fn registry(&self) -> ToolRegistry {
        let outputs = [0, 1].map(|j| {
            let r = self.key(j);
            json!({"key":[r.scope,r.generation,r.object,r.revision,r.range],"text":self.bodies[j]})
        });
        let mut tools = ToolRegistry::new();
        tools
            .register(Arc::new(InProcessTool::new(
                "read".into(),
                "Read an immutable snapshot".into(),
                json!({"type":"object"}),
                None,
                ToolMetadata {
                    effects: ToolEffects::READ_ONLY,
                    approval: Approval::Never,
                    ..Default::default()
                },
                Arc::new(move |input, _| {
                    let v = outputs[input["rev"].as_u64().unwrap() as usize - 1].clone();
                    Box::pin(async move { Ok(ToolOutput::Immediate(v)) })
                }),
            )))
            .unwrap();
        tools
    }
}

fn response(block: Block, stop_reason: StopReason, usage: TokenUsage) -> ModelResponse {
    ModelResponse {
        content: vec![block],
        stop_reason,
        usage,
        option_adjustments: vec![],
    }
}

// Only the shared prefix is scripted. Both arms resume the exact same event list.
struct Seed(Vec<Value>);
#[async_trait::async_trait]
impl ModelAdapter for Seed {
    fn provider_name(&self) -> &str {
        "fixture"
    }
    fn model_name(&self) -> &str {
        "history"
    }
    fn capabilities(&self) -> ModelCapabilities {
        Default::default()
    }
    async fn complete(
        &self,
        m: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let n = m
            .iter()
            .flat_map(|m| &m.content)
            .filter(|b| matches!(b, Block::ToolResult { .. }))
            .count();
        let (out, reason) = if let Some(input) = self.0.get(n) {
            (
                Block::ToolUse {
                    id: format!("r{n}"),
                    name: "read".into(),
                    input: input.clone(),
                },
                StopReason::ToolUse,
            )
        } else {
            (
                Block::Text("Snapshots collected.".into()),
                StopReason::EndTurn,
            )
        };
        Ok(response(out, reason, Default::default()))
    }
}

fn cap_probe() -> bool {
    std::env::var("CAP_PROBE").as_deref() == Ok("1")
}

fn output_limit() -> u32 {
    if cap_probe() {
        512
    } else {
        256
    }
}

fn config(db: Arc<Db>) -> AgentConfig {
    let system = "Use the supplied records. Follow the latest user correction. When asked for JSON return only JSON.";
    let mut c = AgentConfig::builder("paired", "qwen")
        .system_prompt(system)
        .session_store(db, "pair")
        .max_steps(12)
        .build()
        .unwrap();
    c.execution_description.authorization_domain = Some("test".into());
    c.execution_description.policy_revision = Some("1".into());
    c.execution_description.tools = Some([("read".into(), Some("v1".into()))].into());
    c.model.options.max_tokens = Some(output_limit());
    c
}

fn prompt(m: &[Message], tools: &[ToolDef]) -> String {
    let mut p = String::new();
    for msg in m {
        let role = match msg.role {
            Role::Assistant => "assistant",
            Role::System => "system",
            _ => "user",
        };
        p.push_str(&format!("<|im_start|>{role}\n"));
        for b in &msg.content {
            match b {
                Block::Text(s) => p.push_str(s),
                Block::ToolUse { id, name, input } => {
                    p.push_str(&format!("<tool_call>{id} {name} {input}</tool_call>"))
                }
                Block::ToolResult {
                    tool_use_id,
                    content,
                } => p.push_str(&format!(
                    "<tool_response>{tool_use_id} {content}</tool_response>"
                )),
                _ => panic!("unexpected block"),
            }
        }
        if msg.role == Role::System && !tools.is_empty() {
            p.push_str(&format!(
                "\nRecorded tools: {}",
                serde_json::to_string(tools).unwrap()
            ));
        }
        p.push_str("<|im_end|>\n");
    }
    p.push_str("<|im_start|>assistant\n");
    p
}
struct Bench {
    client: Option<reqwest::Client>,
    calls: Mutex<Vec<Value>>,
}
#[async_trait::async_trait]
impl ModelAdapter for Bench {
    fn provider_name(&self) -> &str {
        "llama.cpp"
    }
    fn model_name(&self) -> &str {
        match std::env::var("BENCH_MODEL").as_deref() {
            Ok("qwen3-4b") => "qwen3-4b-instruct-2507-q4_k_m",
            Ok("qwen25-1b5") | Err(_) => "qwen2.5-1.5b-instruct-q4_k_m",
            _ => panic!("Unknown BENCH_MODEL"),
        }
    }
    fn capabilities(&self) -> ModelCapabilities {
        Default::default()
    }
    async fn complete(
        &self,
        m: &[Message],
        t: &[ToolDef],
        _: &RequestOptions,
        tx: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let start = Instant::now();
        let summary = tx.is_none();
        let p = prompt(m, t);
        let v = if let Some(client) = &self.client {
            let payload = json!({
                "prompt": p, "temperature": 0, "seed": 470, "n_predict": output_limit(),
                "cache_prompt": false, "stop": ["<|im_end|>", "<|im_start|>"]
            });
            client
                .post("http://127.0.0.1:8080/completion")
                .json(&payload)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        } else {
            json!({"content":"dry","tokens_evaluated":0,"tokens_predicted":0,"timings":{"cache_n":0}})
        };
        let text = v["content"].as_str().unwrap().to_owned();
        let input = v["tokens_evaluated"].as_u64().unwrap();
        let output = v["tokens_predicted"].as_u64().unwrap();
        if self.client.is_some() {
            assert!(input > 0 && output > 0 && v["truncated"] != true);
        }
        self.calls.lock().unwrap().push(json!({
            "summary":summary, "cache":v["timings"]["cache_n"],
            "in":input, "out":output, "answer":text, "ms":start.elapsed().as_millis(),
            "prompt_ms":v["timings"]["prompt_ms"], "decode_ms":v["timings"]["predicted_ms"],
            "receipts":p.matches("same_as_tool_use_id").count(),
            "prompt_hash":hash(&p), "stop":v["stop_type"]
        }));
        let stop = if v["stop_type"] == "limit" {
            StopReason::MaxTokens
        } else {
            StopReason::EndTurn
        };
        Ok(response(
            Block::Text(text),
            stop,
            TokenUsage {
                input_tokens: input,
                output_tokens: output,
                ..Default::default()
            },
        ))
    }
}

async fn finish((h, mut rx): (RunHandle, EventReceiver)) -> String {
    let mut state = "no_terminal_event".to_string();
    while let Some(e) = rx.recv().await {
        match e {
            RuntimeEvent::RunFailed { error, .. } => state = error,
            RuntimeEvent::RunCompleted { .. } => state = "ok".to_owned(),
            _ => (),
        }
    }
    h.wait().await;
    state
}

async fn pair(i: usize, code: bool, regime: &str, client: Option<reqwest::Client>) {
    let case = Case::new(code, i);
    let control = regime == "control";
    let tight = regime == "tight";
    let order = if control {
        vec![0, 1]
    } else if code {
        vec![0, 0, 0, 1, 1, 1]
    } else {
        vec![0, 0, 0, 0, 0, 1]
    };
    let seed = Seed(order.into_iter().map(|j| case.input(j)).collect());
    let db = Arc::new(Db::new());
    assert_eq!(
        finish(AgentRun::start(
            config(db.clone()),
            case.before.clone().into(),
            Arc::new(seed),
            case.registry()
        ))
        .await,
        "ok"
    );
    let prefix = db.read("pair", 1).await.unwrap();
    let meta = db.get_meta("pair").await.unwrap().unwrap();
    let window = if tight {
        1894 + u64::from(output_limit())
    } else {
        10000
    };
    let first = (i + usize::from(tight) + usize::from(code)).is_multiple_of(2);
    let mut hashes = vec![];
    for (pos, managed) in [first, !first].into_iter().enumerate() {
        let dest = Arc::new(Db::new());
        dest.put_meta(&meta).await.unwrap();
        dest.append("pair", &prefix).await.unwrap();
        let mut cfg = config(dest.clone());
        cfg.runtime.compaction = Some(CompactionConfig {
            threshold: 1.0,
            recent_messages: 8,
        });
        cfg.model.spec.context_window_size = Some(window);
        if managed {
            cfg.context = Some(case.policy());
        }
        let adapter = Arc::new(Bench {
            client: client.clone(),
            calls: Mutex::new(vec![]),
        });
        let tools = case.registry();
        let start = Instant::now();
        let run = AgentRun::resume_with_input(
            cfg,
            case.correction.clone().into(),
            adapter.clone(),
            tools,
        )
        .await
        .unwrap();
        let status = finish(run).await;
        let elapsed = start.elapsed().as_millis();
        assert!(dest.read("pair", 1).await.unwrap().starts_with(&prefix));
        let calls = adapter.calls.lock().unwrap().clone();
        let last = calls.iter().rev().find(|r| r["summary"] == false);
        let answer = last
            .and_then(|c| c["answer"].as_str())
            .and_then(|s| serde_json::from_str::<Value>(s.trim()).ok());
        let pass = status == "ok" && answer.as_ref() == Some(&case.expected);
        let summaries = calls.iter().filter(|r| r["summary"] == true).count();
        let row = json!({
            "i":i, "case":if code {"code"} else {"calendar"}, "regime":regime,
            "window":window, "pos":pos, "managed":managed, "status":status, "pass":pass,
            "expected":case.expected, "dry":client.is_none(), "calls":calls, "ms":elapsed
        });
        println!("PAIR_RESULT {row}");
        if client.is_none() {
            assert_eq!(status, "ok", "{regime}, managed={managed}, code={code}");
            assert_eq!(
                summaries,
                usize::from(tight && !managed),
                "{regime}, managed={managed}, code={code}"
            );
            assert_eq!(
                last.unwrap()["receipts"],
                if !control && managed { 4 } else { 0 }
            );
        }
        if control {
            hashes.push(last.unwrap()["prompt_hash"].clone());
        }
    }
    if control {
        assert_eq!(hashes[0], hashes[1]);
    }
}

async fn shard(i: usize, client: Option<reqwest::Client>) {
    if cap_probe() {
        assert!(i < 2);
        pair(0, i == 0, "tight", client).await;
        return;
    }
    let code = i.is_multiple_of(2);
    for (is_code, regime) in [
        (code, "control"),
        (code, "wide"),
        (!code, "tight"),
        (!code, "wide"),
        (code, "tight"),
    ] {
        pair(i, is_code, regime, client.clone()).await;
    }
}
#[tokio::test]
#[ignore = "Explicit offline fixture check"]
async fn validate_pairs() {
    for i in 0..(if cap_probe() { 2 } else { 4 }) {
        shard(i, None).await;
    }
}
#[tokio::test]
#[ignore = "Requires a local llama.cpp server, see scripts/context-eval"]
async fn measure_pairs() {
    let i = std::env::var("SHARD").unwrap().parse::<usize>().unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(200))
        .build()
        .unwrap();
    shard(i, Some(client)).await;
}
