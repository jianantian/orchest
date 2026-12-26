# Orchest 上下文探针：工具发现、重复观察与子 Agent

2026-12-26 · `b992130c` · 配套[领域建模与决策](orchest-context-management.md)

使用公开 Rust 接口、脚本模型和临时 SQLite。下面两个测试记录基线行为。通过表示成功复现，包括当前尚未解决的问题。将来修复时应改为断言新的语义。

## 复现

从仓库根目录运行。要求本地已有 Cargo 依赖。脚本以独占方式创建临时测试，遇到同名文件时不会覆盖，结束后清理本次创建且未被改动的文件。

```sh
python3 - <<'PYTHON'
from pathlib import Path
import subprocess
doc = Path("docs/research/orchest-context-probes.md").read_text()
marker = chr(96) * 3
sources = [v.split("\n" + marker, 1)[0].rstrip() + "\n"
           for v in doc.split(marker + "rust\n")[1:]]
names = ["research_prefix_probe", "research_fork_probe"]
assert len(sources) == len(names)
created = {}
try:
    for name, source in zip(names, sources):
        target = Path("crates/orchest/tests") / (name + ".rs")
        with target.open("x") as f:
            f.write(source)
        created[target] = source
    subprocess.run([
        "cargo", "test", "--offline", "--locked", "-p", "orchest",
        "--features", "sqlite-session,session-evidence",
        "--test", names[0], "--test", names[1], "--", "--nocapture",
    ], check=True, timeout=300)
finally:
    for target, source in created.items():
        if target.exists() and target.read_text() == source:
            target.unlink()
PYTHON
```

## 1. 请求序列与离线变体

输出元组依次为累计估算输入、累计非公共前缀部分、工具声明变化的请求编号、累计 UTF-8 字节。首轮全部算新增。统一按 `(tools, messages)` 的 JSON 和 cl100k 分词。每次和上一份同策略请求比较最长公共 token 前缀，不模拟缓存 TTL、断点、服务端隐藏提示、协议封装、字段重排或输出费用。

actual 使用实际 adapter 入参。short 仅缩短搜索回执。first 和 last 均保留完整搜索回执，分别将每个对象唯一的完整正文放在最早或最近的结果槽，其余改成短回执。后三种变体分别从原序列离线推导，互不叠加。夹具事先规定两个只读对象版本固定，名字与对象一一对应。程序中的名称判断只用于该夹具。真实 SDK 不能通过工具名、字符串相等或只读标记推断版本和可替代性。

```rust
#![cfg(feature = "sqlite-session")]
use async_trait::async_trait;
use orchest::{
    events::RuntimeEvent,
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, StopReason, StreamEvent, TokenUsage,
    },
    run::{AgentConfig, AgentRun},
    session::SqliteSessionStore,
    tool::{
        in_process::InProcessTool, registry::ToolRegistry, Approval, ToolDef, ToolEffects,
        ToolMetadata, ToolOutput,
    },
};
use serde_json::json;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

type Trace = Vec<(Vec<ToolDef>, Vec<Message>)>;
#[derive(Default)]
struct Script(Mutex<Trace>);
#[async_trait]
impl ModelAdapter for Script {
    fn provider_name(&self) -> &str {
        "mock"
    }
    fn model_name(&self) -> &str {
        "mock"
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    async fn complete(
        &self,
        m: &[Message],
        tools: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let mut trace = self.0.lock().unwrap();
        trace.push((tools.to_vec(), m.to_vec()));
        let calls = m
            .iter()
            .flat_map(|x| &x.content)
            .filter(|b| matches!(b,ContentBlock::ToolUse{name,..} if name!="search_tools"))
            .count();
        let (block, stop_reason) = if calls >= 8 || trace.len() > 12 {
            (ContentBlock::Text("done".into()), StopReason::EndTurn)
        } else {
            let target = if calls < 6 { "read_alpha" } else { "read_beta" };
            let (name, input) = if tools.iter().any(|t| t.name == target) {
                (target, json!({}))
            } else {
                ("search_tools", json!({"query":target,"top_k":1}))
            };
            (
                ContentBlock::ToolUse {
                    id: format!("c{}", trace.len()),
                    name: name.into(),
                    input,
                },
                StopReason::ToolUse,
            )
        };
        Ok(ModelResponse {
            content: vec![block],
            usage: TokenUsage::default(),
            stop_reason,
            option_adjustments: vec![],
        })
    }
}
fn registry(n: usize) -> ToolRegistry {
    let mut r = ToolRegistry::new();
    for i in 0..n {
        let name = match i {
            0 => "read_alpha".into(),
            1 => "read_beta".into(),
            _ => format!("unrelated_{i}"),
        };
        let mut props = json!({});
        for j in 0..16 {
            props[format!("filter_{j}")] = json!({"type":"string","description":format!("Optional query parameter {j} for {name}")});
        }
        let tool = InProcessTool::new(
            name,
            "Read records".into(),
            json!({"type":"object","properties":props}),
            None,
            ToolMetadata {
                effects: ToolEffects::NONE,
                approval: Approval::Never,
                ..Default::default()
            },
            Arc::new(|_, _| {
                Box::pin(async { Ok(ToolOutput::Immediate(json!("record ".repeat(256)))) })
            }),
        );
        r.register(Arc::new(tool)).unwrap();
    }
    r
}
// Offline oracle for this fixture only. The two tools read distinct immutable
// objects at v1 and always return the entire object. Never infer from JSON alone.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Layout {
    Actual,
    Short,
    KeepFirst,
    KeepLast,
}
fn measure(
    trace: &Trace,
    layout: Layout,
    bpe: &tiktoken_rs::CoreBPE,
) -> (usize, usize, Vec<usize>, usize) {
    let mut total = 0;
    let mut bytes = 0;
    let mut fresh = 0;
    let mut prev = vec![];
    let mut changes = vec![];
    for (i, (defs, msgs)) in trace.iter().enumerate() {
        let mut copy = msgs.clone();
        if matches!(layout, Layout::KeepFirst | Layout::KeepLast) {
            let mut objects = std::collections::BTreeMap::new();
            let mut keep = std::collections::BTreeMap::new();
            for b in msgs.iter().flat_map(|m| &m.content) {
                if let ContentBlock::ToolUse { id, name, .. } = b {
                    if matches!(name.as_str(), "read_alpha" | "read_beta") {
                        objects.insert(id, name);
                        if layout == Layout::KeepFirst {
                            keep.entry(name).or_insert(id);
                        } else {
                            keep.insert(name, id);
                        }
                    }
                }
            }
            for b in copy.iter_mut().flat_map(|m| &mut m.content) {
                if let ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                } = b
                {
                    if let Some(name) = objects.get(&*tool_use_id) {
                        assert_eq!(*content, json!("record ".repeat(256)));
                        if keep[name] != tool_use_id {
                            *content = json!({"same_version": "v1","object":name});
                        }
                    }
                }
            }
        }
        if layout == Layout::Short {
            for b in copy.iter_mut().flat_map(|m| &mut m.content) {
                if let ContentBlock::ToolResult { content, .. } = b {
                    if let Some(hit) = content.pointer("/0/input_schema") {
                        assert!(hit.is_object());
                        let name = content[0]["name"].clone();
                        assert!(defs.iter().any(|t| t.name == name));
                        *content = json!([{"name":name}]);
                    }
                }
            }
        }
        let serialized = serde_json::to_string(&(defs, copy)).unwrap();
        bytes += serialized.len();
        let encoded = bpe.encode_ordinary(&serialized);
        let common = encoded
            .iter()
            .zip(&prev)
            .take_while(|(a, b)| a == b)
            .count();
        if i > 0 && trace[i - 1].0 != *defs {
            changes.push(i + 1);
        }
        total += encoded.len();
        fresh += encoded.len() - common;
        prev = encoded;
    }
    (total, fresh, changes, bytes)
}
#[tokio::test]
async fn prefix_probe() {
    let bpe = tiktoken_rs::cl100k_base().unwrap();
    for n in [2, 32] {
        for search in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("db");
            let config = || {
                let mut c = AgentConfig::builder("agent", "mock/mock")
                    .session_store(Arc::new(SqliteSessionStore::open(&db).unwrap()), "s")
                    .max_steps(20)
                    .build()
                    .unwrap();
                c.runtime.tool_search_enabled = search;
                c
            };
            let model = Arc::new(Script::default());
            let (h, mut rx) = AgentRun::start(
                config(),
                "inspect records".into(),
                model.clone(),
                registry(n),
            );
            let mut ok = false;
            while let Some(e) = rx.recv().await {
                ok |= matches!(e, RuntimeEvent::RunCompleted { .. });
            }
            h.wait().await;
            assert!(ok);
            {
                let t = model.0.lock().unwrap();
                assert_eq!(t.len(), if search { 11 } else { 9 });
                let base = measure(&t, Layout::Actual, &bpe);
                let short = measure(&t, Layout::Short, &bpe);
                let first = measure(&t, Layout::KeepFirst, &bpe);
                let last = measure(&t, Layout::KeepLast, &bpe);
                assert_eq!(first.3, last.3);
                assert!(first.1 < last.1);
                println!(
                    "n={n} search={search} calls={} actual={base:?} short={short:?} first={first:?} last={last:?}",
                    t.len()
                );
                assert_eq!(base.2, if search { vec![2, 9] } else { vec![] });
            }
            if search {
                let second = Arc::new(Script::default());
                let (h, mut rx) = AgentRun::resume(config(), second.clone(), registry(n))
                    .await
                    .unwrap();
                while rx.recv().await.is_some() {}
                h.wait().await;
                let t = second.0.lock().unwrap();
                let names = t[0].0.iter().map(|d| d.name.as_str()).collect::<Vec<_>>();
                println!("resume={names:?}");
                assert_eq!(names, vec!["search_tools"]);
                assert!(t[0].1.iter().flat_map(|m|&m.content).any(|b|matches!(b,ContentBlock::ToolResult{content,..} if content.pointer("/0/input_schema").is_some())));
            }
        }
    }
}
```

## 2. 子 Agent 的首个请求

父 Agent 发起一个委派。检查父模型第二次请求是否有对应结果，以及子模型第一次请求中出现了哪些父级消息。0 代表 Fresh，其余数值代表 Fork 的 depth。测试没有使用外部模型，不推断任意提供方是否接受该序列。

```rust
//! Characterization, not the desired contract. Captures the child adapter input.
use async_trait::async_trait;
use orchest::model::{
    ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
    RequestOptions, Role, StopReason, StreamEvent, TokenUsage,
};
use orchest::run::{AgentConfig, AgentRun};
use orchest::tool::{registry::ToolRegistry, ContextMode, ToolDef};
use serde_json::json;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Default)]
struct FakeAdapter {
    parent: bool,
    calls: Mutex<Vec<Vec<Message>>>,
}

#[async_trait]
impl ModelAdapter for FakeAdapter {
    fn provider_name(&self) -> &str {
        "mock"
    }
    fn model_name(&self) -> &str {
        "mock"
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    async fn complete(
        &self,
        messages: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let mut calls = self.calls.lock().unwrap();
        calls.push(messages.to_vec());
        let (item, stop_reason) = if self.parent && calls.len() == 1 {
            (
                ContentBlock::ToolUse {
                    id: "delegate-1".into(),
                    name: "spawn_child".into(),
                    input: json!({"input":"CHILD_REQUEST"}),
                },
                StopReason::ToolUse,
            )
        } else {
            (ContentBlock::Text("done".into()), StopReason::EndTurn)
        };
        Ok(ModelResponse {
            content: vec![item],
            usage: TokenUsage::default(),
            stop_reason,
            option_adjustments: vec![],
        })
    }
}

fn config(name: &str) -> AgentConfig {
    let mut cfg = AgentConfig::builder(name, "mock/mock")
        .max_steps(4)
        .build()
        .unwrap();
    cfg.system_prompt = format!("{name}_SYSTEM");
    cfg
}

async fn probe(depth: usize) {
    let mode = match NonZeroUsize::new(depth) {
        Some(depth) => ContextMode::Fork { depth },
        None => ContextMode::Fresh,
    };
    let parent = Arc::new(FakeAdapter {
        parent: true,
        ..Default::default()
    });
    let child = Arc::new(FakeAdapter::default());
    let mut registry = ToolRegistry::new();
    registry
        .register(
            config("CHILD")
                .as_tool("spawn_child", "delegate")
                .model(child.clone())
                .registry(ToolRegistry::new())
                .context_mode(mode)
                .build()
                .unwrap(),
        )
        .unwrap();
    let (handle, mut rx) = AgentRun::start(
        config("PARENT"),
        "PARENT_REQUEST".into(),
        parent.clone(),
        registry,
    );
    while rx.recv().await.is_some() {}
    handle.wait().await;
    let parent_calls = parent.calls.lock().unwrap();
    assert_eq!(parent_calls.len(), 2);
    assert!(parent_calls[1].iter().flat_map(|m| &m.content).any(
        |b| matches!(b,ContentBlock::ToolResult {tool_use_id,..} if tool_use_id=="delegate-1")
    ));
    let child_calls = child.calls.lock().unwrap();
    assert_eq!(child_calls.len(), 1);
    let messages = &child_calls[0];
    println!("{mode:?} child={messages:?}");
    let blocks = || messages.iter().flat_map(|m| &m.content);
    assert_eq!(
        blocks()
            .filter(|b| matches!(b,ContentBlock::ToolUse{id,..} if id=="delegate-1"))
            .count(),
        usize::from(depth > 0)
    );
    assert!(!blocks().any(|b| matches!(b, ContentBlock::ToolResult { .. })));
    assert_eq!(
        blocks().any(|b| matches!(b,ContentBlock::Text(s) if s=="PARENT_REQUEST")),
        depth >= 2
    );
    assert_eq!(
        blocks().any(|b| matches!(b,ContentBlock::Text(s) if s=="PARENT_SYSTEM")),
        depth >= 3
    );
    assert_eq!(messages.last().unwrap().role, Role::User);
    assert_eq!(
        messages.last().unwrap().content,
        vec![ContentBlock::Text("CHILD_REQUEST".into())]
    );
}

#[tokio::test]
async fn observe_real_delegation() {
    for depth in [0, 1, 2, 3] {
        tokio::time::timeout(Duration::from_secs(10), probe(depth))
            .await
            .unwrap();
    }
}
```
