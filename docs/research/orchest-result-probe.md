# Orchest 实验记录：两份回答与一条失败日志

配套分析见[结果读取与执行证据](minimax-bunny-durable-execution.md)。基线为 `b992130c`。本实验仅依赖 Rust SDK 和仓库现有测试依赖，脚本模型不访问网络。用临时目录模拟独立的宿主原件存储，每组结束自动清理。

## 复现

从仓库根目录执行。脚本以独占方式创建临时集成测试，遇到同名文件会停止，结束时仅清理自己创建的文件。离线模式要求本地已有依赖。

```sh
python3 - <<'PYTHON'
from pathlib import Path
import subprocess
doc = Path("docs/research/orchest-result-probe.md").read_text()
marker = chr(96) * 3
source = doc.split(marker + "rust\n", 1)[1].split("\n" + marker, 1)[0] + "\n"
target = Path("crates/orchest/tests/research_result_probe.rs")
with target.open("x") as f:
    f.write(source)
try:
    subprocess.run([
        "cargo", "test", "--offline", "--locked", "-p", "orchest",
        "--features", "sqlite-session,session-evidence",
        "--test", target.stem, "--", "--nocapture",
    ], check=True, timeout=180)
finally:
    if target.read_text() == source:
        target.unlink()
PYTHON
```

## 如何读结果

- 三种模式都应读到两条已提交的 RunEnded，主流只出现第二条的 RunCompleted。普通快照的耐久水位为空，可靠输入快照能覆盖第二条终态。不要依赖具体序号。
- Raw 直接返回日志，历史与事件都不含尾部失败行。Summary 将短引用同时交给模型和宿主。Split 将短引用交给模型，给宿主的长详情仍被截断。后两种模式按固定的测试引用读取临时文件，删除原件后仍可读回已有的第一份回答。
- 脚本只验证数据路径。固定引用仅在单会话临时目录内使用，未实现生产授权、模型主动取回、进程强杀或 SSE 重连。

## 测试源码

```rust
#![cfg(feature = "sqlite-session")]
use async_trait::async_trait;
use orchest::{
    events::RuntimeEvent,
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, Role, StopReason, StreamEvent, TokenUsage,
    },
    run::{AgentConfig, AgentRun},
    session::{
        input::*,
        inspection::{inspect_session, SessionReader},
        SessionEventKind as K, SessionStore, SqliteSessionStore,
    },
    tool::{
        registry::ToolRegistry, Approval, JsonSchema, Tool, ToolContext, ToolDef, ToolEffects,
        ToolError, ToolMetadata, ToolOutput,
    },
};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::{mpsc, Notify};

#[derive(Default)]
struct Script {
    started: Notify,
    go: Notify,
}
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
        _: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let (block, stop_reason) = match &m.last().unwrap().content[0] {
            ContentBlock::Text(t) if t == "first" => {
                self.started.notify_one();
                self.go.notified().await;
                (
                    ContentBlock::ToolUse {
                        id: "c".into(),
                        name: "logs".into(),
                        input: json!({}),
                    },
                    StopReason::ToolUse,
                )
            }
            ContentBlock::ToolResult { content, .. } => {
                assert!(!content.to_string().contains("host_only"));
                (
                    ContentBlock::Text(
                        if content.get("ref").is_some() {
                            "first-ref"
                        } else {
                            "first-cut"
                        }
                        .into(),
                    ),
                    StopReason::EndTurn,
                )
            }
            ContentBlock::Text(t) if t == "second" => (
                ContentBlock::Text("second-done".into()),
                StopReason::EndTurn,
            ),
            other => panic!("{other:?}"),
        };
        Ok(ModelResponse {
            content: vec![block],
            usage: TokenUsage::default(),
            stop_reason,
            option_adjustments: vec![],
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum ModeOfReturn {
    Raw,
    Summary,
    Split,
}
struct Logs {
    meta: ToolMetadata,
    mode: ModeOfReturn,
    path: std::path::PathBuf,
}
#[async_trait]
impl Tool for Logs {
    fn name(&self) -> &str {
        "logs"
    }
    fn description(&self) -> &str {
        "Synthetic log"
    }
    fn input_schema(&self) -> &JsonSchema {
        &Value::Null
    }
    fn output_schema(&self) -> Option<&JsonSchema> {
        None
    }
    fn metadata(&self) -> &ToolMetadata {
        &self.meta
    }
    async fn execute(&self, _: Value, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let raw = format!("{}FAIL-947", "ok\n".repeat(2000));
        if self.mode == ModeOfReturn::Raw {
            return Ok(ToolOutput::Immediate(json!(raw)));
        }
        tokio::fs::write(&self.path, &raw).await.unwrap();
        if self.mode == ModeOfReturn::Summary {
            return Ok(ToolOutput::Immediate(json!({"ref":"log-v1","failed":1})));
        }
        Ok(ToolOutput::Structured {
            model_output: json!({"ref":"log-v1","failed":1}),
            details: json!({"host_only":raw}),
            external_usage: None,
        })
    }
}
#[tokio::test]
async fn durable_results() {
    for mode in [
        ModeOfReturn::Raw,
        ModeOfReturn::Summary,
        ModeOfReturn::Split,
    ] {
        let compact = mode != ModeOfReturn::Raw;
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("db");
        let path = dir.path().join("log-v1");
        let store = Arc::new(SqliteSessionStore::open(&db).unwrap());
        let cfg = AgentConfig::builder("agent", "mock/mock")
            .session_store(store, "s")
            .max_steps(8)
            .build()
            .unwrap();
        let model = Arc::new(Script::default());
        let mut registry = ToolRegistry::new();
        let meta = ToolMetadata {
            effects: ToolEffects::UNKNOWN,
            approval: Approval::Never,
            max_output_tokens: Some(64),
            ..Default::default()
        };
        registry
            .register(Arc::new(Logs {
                meta,
                mode,
                path: path.clone(),
            }))
            .unwrap();
        let (h, mut rx) = AgentRun::start(cfg, "first".into(), model.clone(), registry);
        tokio::time::timeout(std::time::Duration::from_secs(5), model.started.notified())
            .await
            .unwrap();
        let a = h
            .reliable_input(None, Command::Inspect)
            .await
            .unwrap()
            .address;
        h.reliable_input(
            Some(&a),
            Command::Submit(Submission {
                id: "next".into(),
                role: Role::User,
                mode: Mode::FollowUp,
                content: vec![ContentBlock::Text("second".into())],
            }),
        )
        .await
        .unwrap();
        model.go.notify_one();
        let mut stream = vec![];
        let mut tool = vec![];
        while let Some(e) = rx.recv().await {
            match e {
                RuntimeEvent::RunCompleted { output, .. } => stream.push(output),
                RuntimeEvent::ToolCallCompleted { output, .. } => tool.push(output),
                _ => {}
            }
        }
        h.wait().await;

        let reader = SqliteSessionStore::open_reader(db.clone()).await.unwrap();
        let report = inspect_session(&reader, "s").await.unwrap();
        let snap = reader.snapshot("s").await.unwrap();
        assert_eq!(snap.identity, Some((a.scope.clone(), a.instance)));
        assert_eq!(snap.durable_seq, None);
        assert_eq!(report.durable_seq, None);
        let snap = reader.input_snapshot("s").await.unwrap();
        assert_eq!(snap.identity, Some((a.scope.clone(), a.instance)));
        let durable = snap.durable_seq.unwrap();
        let events = snap.events.into_iter().filter(|e| e.seq <= durable);
        let mut ended = vec![];
        let mut results = vec![];
        for e in events {
            match e.kind {
                K::RunEnded { output, .. } => ended.push((e.seq, output)),
                K::ToolResult { content, .. } => results.push(content),
                _ => {}
            }
        }
        let receipt = request(&reader, "s", Some(&a), Command::Query("next".into()))
            .await
            .unwrap();
        println!(
            "mode={mode:?} durable={durable} stream={stream:?} ended={ended:?} receipt={:?} results={results:?}",
            receipt.status
        );
        assert_eq!(stream, vec![json!("second-done")]);
        assert_eq!(ended.len(), 2);
        assert_eq!(ended[1].1, "second-done");
        assert!(ended[0].0 < ended[1].0);
        assert_eq!(report.terminal.unwrap().seq, ended[1].0);
        assert_eq!(ended[1].0, receipt.status.unwrap().terminal.unwrap());
        assert!(ended[1].0 <= receipt.durable.unwrap());
        assert_eq!(tool.len(), 1);
        if mode == ModeOfReturn::Summary {
            assert_eq!(tool, results);
        } else {
            assert!(tool[0].as_str().unwrap().ends_with("[output truncated]"));
        }
        assert_eq!(results.len(), 1);
        assert!(!results[0].to_string().contains("FAIL-947"));
        if compact {
            assert_eq!(results[0]["ref"], "log-v1");
            assert!(std::fs::read_to_string(&path)
                .unwrap()
                .ends_with("FAIL-947"));
            std::fs::remove_file(&path).unwrap();
            assert!(!path.exists());
            let again = reader.input_snapshot("s").await.unwrap();
            assert!(again.events.iter().any(|e| {
                e.seq == ended[0].0
                    && matches!(&e.kind, K::RunEnded { output, .. } if output == "first-ref")
            }));
            assert_eq!(ended[0].1, "first-ref");
        } else {
            assert_eq!(results[0], tool[0]);
            assert_eq!(ended[0].1, "first-cut");
        }
    }
}

```
