# 0.8.0 公开包复现

[审查结论](../../maturity-review.md) · [规格](spec.md)

在仓库外的新目录创建下列三个文件，先创建 `src/bin`。无工作区补丁、模型凭证或产品数据。首轮用 Cargo 生成依赖锁，后续保留同一份锁。本次使用 Apple M6、macOS arm64、rustc 1.99.1。直接依赖锁定公开 orchest 0.8.0，其他传递依赖可能随重新解析而变化。

~~~sh
cargo generate-lockfile
cargo tree --locked -p orchest --depth 0
cargo run --locked --release --bin maturity
cargo run --locked --bin retry
~~~

## 观测边界

每个规模新建一份文件库，批量追加 20、200 或 2,000 组最小合成记录。每组五条事件包括一次启动、工作开始、两条各 128 个 ASCII 字符的消息和一个终态。它们用于测量投影，不包含完整工具循环。写入、打开、取得地址和首次全量校验不计时。一个只读连接，串行执行，每项预热一次后取五次中位数。导出计入编码，未落盘。首轮校验元数据声明的步数。没有模拟真实业务分布，机器负载可能影响绝对值。

输出列依次为事件数、读取方式、毫秒与文档字节数。补读末列为占位零。empty 是没有新事件的尾页，last 和 first 各取一个终态，atif5 和 atif 分别导出固定五条与全量。使用默认披露策略。

~~~text
100 empty 0.07 0
100 last 0.06 0
100 first 0.06 0
100 atif5 0.07 708
100 atif 0.16 8832
1000 empty 0.44 0
1000 last 0.46 0
1000 first 0.43 0
1000 atif5 0.42 708
1000 atif 1.32 87256
10000 empty 3.53 0
10000 last 4.34 0
10000 first 3.97 0
10000 atif5 3.97 708
10000 atif 13.19 885860
~~~

第二项实验固定返回 503，外层只复现相同错误下的调用次数，省去宿主额外等待。内部保留 SDK 推荐退避。每行依次为外层调用数、SDK 重试开关与适配器调用总数。没有发出网络请求，不能由此推断传输层请求数、模型是否执行或实际收费。

~~~text
1 false 1
3 false 3
1 true 4
3 true 12
~~~

## Cargo.toml

~~~toml
[workspace]
[package]
name = "maturity"
version = "0.0.0"
edition = "2021"

[dependencies]
orchest = { version = "=0.8.0", features = ["sqlite-session", "atif"] }
serde_json = "1"
tempfile = "3"
async-trait = "0.1"
tokio = { version = "1", features = ["full"] }
~~~

## src/main.rs

~~~rust
use orchest::{
    model::{ContentBlock, StopReason},
    run::RunId,
    session::{
        input::{request, Command, Fact},
        results::{read_results, ResultQuery},
        SessionEventKind as K, SessionLog, SessionMeta, SessionStore, SqliteSessionStore,
    },
    trajectory::{Disclosure, Trajectory},
};
use std::time::Instant;

#[tokio::main]
async fn main() {
    for n in [20, 200, 2000] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("db");
        let store = SqliteSessionStore::open(&db).unwrap();
        store
            .put_meta(&SessionMeta::new("s", "agent"))
            .await
            .unwrap();
        let mut log = SessionLog::new();
        for _ in 0..n {
            log.append(K::RunStarted {
                run_id: RunId::new(),
                agent_name: "agent".into(),
            });
            log.append(K::InputV1 { fact: Fact::Start });
            log.append(K::UserMessage {
                content: vec![ContentBlock::Text("x".repeat(128))],
            });
            log.append(K::AssistantMessage {
                content: vec![ContentBlock::Text("y".repeat(128))],
            });
            log.append(K::RunEnded {
                output: "ok".into(),
                stop_reason: StopReason::EndTurn,
            });
        }
        store.append("s", log.events()).await.unwrap();
        store.flush("s").await.unwrap();
        let address = request(&store, "s", None, Command::Inspect)
            .await
            .unwrap()
            .address;
        let reader = SqliteSessionStore::open_reader(db).await.unwrap();
        let mut query = ResultQuery::new(address);
        let end = 5 * n;
        assert_eq!(
            read_results(&reader, &query).await.unwrap().results.len() as u64,
            n
        );
        for (name, after, through) in [
            ("empty", end, end),
            ("last", end - 1, end),
            ("first", 0, 5),
            ("atif5", 0, 5),
            ("atif", 0, end),
        ] {
            query.after = after;
            query.through = Some(through);
            let mut ms = Vec::new();
            let mut bytes = 0;
            for i in 0..6 {
                let start = Instant::now();
                if name.starts_with("atif") {
                    let doc = Trajectory::committed(
                        "sample",
                        &reader,
                        &query.address,
                        through,
                        &Disclosure::default(),
                    )
                    .await
                    .unwrap();
                    bytes = doc.as_jsonl().len();
                    if i == 0 {
                        let v: serde_json::Value =
                            serde_json::from_str(doc.as_jsonl().lines().nth(1).unwrap()).unwrap();
                        assert_eq!(
                            v["trajectory"]["step_count"].as_u64().unwrap(),
                            through / 5 * 2
                        );
                    }
                } else {
                    let page = read_results(&reader, &query).await.unwrap();
                    assert_eq!(page.through, through);
                    assert_eq!(page.results.len(), usize::from(after < through));
                }
                if i > 0 {
                    ms.push(start.elapsed().as_secs_f64() * 1000.);
                }
            }
            ms.sort_by(f64::total_cmp);
            println!("{end} {name} {:.2} {bytes}", ms[2]);
        }
    }
}
~~~

## src/bin/retry.rs

~~~rust
use async_trait::async_trait;
use orchest::{
    atomic::{complete, CompletionRequest},
    model::{
        Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse, RequestOptions,
        StreamEvent, ToolDef,
    },
    run::RetryPolicy,
};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use tokio::sync::mpsc;

struct Busy(AtomicUsize);

#[async_trait]
impl ModelAdapter for Busy {
    fn provider_name(&self) -> &str {
        "test"
    }
    fn model_name(&self) -> &str {
        "busy"
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        self.0.fetch_add(1, Relaxed);
        Err(ModelError {
            message: "busy".into(),
            provider: None,
            code: None,
            status: Some(503),
            retry_after_secs: None,
            upstream: None,
        })
    }
}

#[tokio::main]
async fn main() {
    for (outer, inner, expected) in [(1, false, 1), (3, false, 3), (1, true, 4), (3, true, 12)] {
        let model = Busy(AtomicUsize::new(0));
        for _ in 0..outer {
            let req = CompletionRequest {
                system: None,
                user: "test".into(),
                options: RequestOptions::default(),
                retry_policy: inner.then(RetryPolicy::recommended),
            };
            assert_eq!(complete(&model, req).await.unwrap_err().status, Some(503));
        }
        let calls = model.0.load(Relaxed);
        println!("{outer} {inner} {calls}");
        assert_eq!(calls, expected);
    }
}
~~~
