# Quickstart：从零到一个可运行的 agent

本教程带你用 Rust 从零跑通一个最小 Orchest agent：配置 provider、注册一个 tool、启动 run、监听事件流。运行流程与 [`examples/rust/basic_agent_run.rs`](../../examples/rust/basic_agent_run.rs) 一致，可直接 `cargo run --example basic_agent_run` 运行。

> Python / TypeScript 用户请看 [SDK · Python](./sdk-python.md) 和 [SDK · TypeScript](./sdk-typescript.md)。
> 高风险 tool、延迟发现和并行执行请看 [Tool Surface Patterns](./tool-surface.md)。

> Rust 自动选路见[模型发现与协议选择](model-protocols.md)。生成选项和原生接口见[三种生成协议](protocol-conformance.md)。
> OpenAI 调用见 [流式函数与推理](openai-streaming.md)。

> 使用 0.9.0 的宿主可直接[等待就绪、确认输入并读取根结果](run-controls.md)。需要限制技能访问时，请配置[最小权限](skill-permissions.md)。升级步骤见[版本说明](../releases/0.9.0.md)。

已有请求和回复记录的宿主可按[本地反馈指南](feedback.md)核对覆盖率。采集由宿主启用，配套脚本在仓库中提供。

## 1. 前置条件

- Rust toolchain（stable）
- 一个 provider 的 API key。本教程以 Anthropic 为例，读取环境变量 `ANTHROPIC_API_KEY`：

  ```bash
  export ANTHROPIC_API_KEY=sk-...
  ```

## 2. 添加依赖

在你的 `Cargo.toml`：

```toml
[dependencies]
orchest = "0.9"
orchest-provider = { version = "0.9", features = ["llm"] }
tokio = { version = "1", features = ["full"] }
async-trait = "0.1"
serde_json = "1"
```

> Rust `0.9.0` 已发布到 [crates.io](https://crates.io/crates/orchest/0.9.0)。`orchest-provider` 的 feature 决定编进哪些 provider，`llm` 只拉 REST 层。

## 3. 配置 provider

`create_adapter_from_config` 接收一个 `ProviderRuntimeConfig`，返回一个 `Box<dyn ModelAdapter>`，用 `Arc::from` 转成 run loop 需要的 `Arc<dyn ModelAdapter>`：

```rust
use std::sync::Arc;
use orchest::model::ModelAdapter;

let model: Arc<dyn ModelAdapter> =
    Arc::from(orchest_provider::create_adapter_from_config(
        orchest_provider::ProviderRuntimeConfig {
            model: "anthropic/claude-sonnet-4-6".into(),
            api_key: None,
            api_key_env: Some("ANTHROPIC_API_KEY".into()),
            api_url: None,
            max_tokens: Some(1024),
        },
    )?);
```

- **model 字符串是 `provider/model`**：前缀选 provider（`anthropic` / `openai` / `deepseek` / `openrouter`），后缀是该 provider 的原生模型名。
- **API key 解析顺序**：显式 `api_key` → `api_key_env` 指定的环境变量 → provider 默认环境变量。本例用 `api_key_env`。

### Chat 模型的窗口和费用

目录外的模型可以直接调用。自定义部署和网关不会继承同名直连模型的窗口或价格。可用 `orchest_provider::create_adapter_with_facts(config, facts)` 为单个部署传入 `ChatModelFacts`，其中 `context_window_size` 和 `max_output_tokens` 是 token 上限，`pricing` 按指定币种每百万 token 计价。运行时单独设置的 `ModelSpec.context_window_size` 仍优先生效。窗口未知时，运行时跳过基于窗口的预检和自动压缩。

#### 只读检查与条件恢复

启用 `sqlite-session` 即可检查本地文件，不需要启用 `session-evidence`。检查本身只需要路径与会话 ID。下例针对已结束、无工具和待审批请求的纯文本会话。只有宿主明确要求新一轮时才使用预先配置的模型和注册表。找回已有回答请[只读补读](committed-results.md)。

```rust
use orchest::session::{SqliteSessionStore, inspection::{inspect_session, Outcome}};
use orchest::run::AgentRun;
use std::sync::Arc;

let reader = SqliteSessionStore::open_reader(path.clone()).await?;
let report = inspect_session(&reader, "example").await?;
drop(reader);
if let Some(end) = &report.terminal {
    println!("terminal {:?} at {}", end.kind, end.seq);
}
// Continue only after the host has checked the report and requested a new turn.
if continue_requested && !report.usage.needs_reconciliation && report.open_step.is_none()
    && report.terminal.as_ref().is_some_and(|t| t.kind == Outcome::Completed)
{
    if let Some(observed) = report.observation {
        let store = Arc::new(SqliteSessionStore::open(&path)?);
        let mut next = config.with_session_store(store, "example");
        next.resume_condition = Some(observed);
        let (run, mut events) = AgentRun::resume_with_input(
            next, "continue".into(), model, registry,
        ).await?;
        while events.recv().await.is_some() {}
        let outcome = run.outcome()?;
        run.wait().await;
        // This checks run status only. See section 6 before delivering any text.
        if !matches!(outcome, orchest::run::RunOutcome::Completed { .. }) {
            return Err("continuation did not complete".into());
        }
    }
}
```

自有存储可以先运行[宿主会话一致性检查](../../examples/rust/session-store-contract/README.md)，分别验证普通日志、条件恢复和可靠输入。

`SessionReader` 允许宿主提供一致快照。独立只读后端只需实现这一接口。要允许条件恢复，写入后端还须实现 `SessionStore::acquire_writer` 与 `guarded_reader`，并确保所有写入者遵守同一把锁。直接用 SQL 或底层 append 绕开写锁的操作不在此保证内。会话末序号、存储范围、会话键或实例变化会返回 `StaleObservation`，请重新检查。旧会话没有实例证明时 observation 为空，不能把空值传给普通恢复来代替条件检查。

`observed_seq` 是可读末尾。内置后端不推断历史刷盘状态，`durable_seq` 为未知。检查不会补写、flush、关闭中断步骤或查询远端。终态仅有种类与事件位置，不能用它直接显示正文。开放步骤不证明执行者已经退出，历史请求不能凭此答复。若有未结算派发，请先核实外部副作用。普通日志不能证明全部尝试的费用。严格预算下应先核对 `usage.unconfirmed_steps`。

需要比较配置时，调用 `inspect_session_with(&reader, id, Some(&description))`。模型标识按 `provider/model` 填写，窗口以 token 计，工具映射由注册名指向宿主维护的实现版本。工具差异的键为名称的 SHA-256 十六进制摘要。用 `config.execution_description` 提供非敏感的授权域、策略修订与工具版本。运行时从实际模型、窗口与注册表生成描述。任一许可依据缺失或变化时重新判断权限。摘要值可用于关联，请勿传入密钥。旧版日志读者需要升级以识别 `ExecutionDescribed`。

#### 长会话与上下文压缩

Rust 在构建 AgentConfig 时可调用 `.enable_compaction(orchest::run::CompactionConfig::default())`。压缩默认关闭，已知窗口时仍会预检。开启后，常规压缩在响应报告的输入与输出用量之和达到窗口的 80% 时尝试，目标保留最近 10 条消息，两次成功的常规压缩至少间隔 5 步。工具调用和结果必须完整保留或一起进入摘要。最近的用户更正受保护，实际保留条数可能变化。

预检对 Hook 处理后的消息和实际工具定义按 JSON 估算。消息字节上界可放下时直接通过，否则用 cl100k 分词。输出预留优先取请求选项的 max_tokens，其次取 ModelSpec 的 max_tokens。两者均未知时只检查已知部分。摘要单独计算包装提示与预留。提供方封装、媒体展开和实际分词可能不同，预检无法保证服务端接受请求。

开启压缩且预检超限时，运行时允许 Hook 在 `on_context_overflow` 中缩减临时材料，每步最多一轮。若仍超限，可跳过冷却尝试摘要。预检、重试和响应后压缩共享每步一次摘要的上限。请把可重建资料加在连续历史的首尾。若 Hook 改写了历史内部且缩减后仍超限，运行时会拒绝请求。必须跨轮保留的指令可用 `RunHandle::set_instruction` 按键设置，用 `revoke_instruction` 撤销。交接给其他 Agent 时不继承这些指令。

摘要可能遗漏细节。响应后摘要失败会保留原历史与已取得的响应。预检无法安全缩减或提供方明确报告超窗时，查看 [run_failed](events.md) 的 kind。收到 `ContextCompacted` 只说明投影已更新，确认跨进程恢复还需检查会话持久化结果。

没有美元价格时，SDK 保留 token 用量，`cost_usd` 为 `None`。显式美元零价且服务返回用量时，费用为 `Some(0.0)`。`BudgetGuard` 跳过未知费用，混合调用的金额只包含已知小计。需要严格金额上限的应用应在调用前拒绝缺少美元价格或无法完整计量的部署。

## 4. 注册一个 tool

这个示例返回固定时间，实际使用时请替换成真实时钟。实现 `Tool` trait 的 6 个方法，包装成 `Arc<dyn Tool>` 注册进 `ToolRegistry`：

```rust
use std::sync::OnceLock;
use orchest::tool::{
    Approval, JsonSchema, Tool, ToolContext, ToolEffects, ToolError, ToolMetadata, ToolOutput,
};
use async_trait::async_trait;
use serde_json::json;

struct CurrentTimeTool;

fn empty_object_schema() -> &'static JsonSchema {
    static SCHEMA: OnceLock<JsonSchema> = OnceLock::new();
    SCHEMA.get_or_init(|| json!({ "type": "object", "properties": {} }))
}

fn time_tool_metadata() -> &'static ToolMetadata {
    static META: OnceLock<ToolMetadata> = OnceLock::new();
    META.get_or_init(|| ToolMetadata {
        effects: ToolEffects::NONE,
        approval: Approval::Never,
        ..ToolMetadata::default()
    })
}

#[async_trait]
impl Tool for CurrentTimeTool {
    fn name(&self) -> &str { "get_current_time" }
    fn description(&self) -> &str { "Return the current UTC time as an ISO-8601 string." }
    fn input_schema(&self) -> &JsonSchema { empty_object_schema() }
    fn output_schema(&self) -> Option<&JsonSchema> { None }
    fn metadata(&self) -> &ToolMetadata { time_tool_metadata() }
    async fn execute(&self, _input: serde_json::Value, _ctx: &ToolContext)
        -> Result<ToolOutput, ToolError>
    {
        Ok(ToolOutput::Immediate(json!({ "utc": "2026-06-06T00:00:00Z" })))
    }
}
```

要点：

- `input_schema()` / `metadata()` 可以借用工具实例中的字段。这里用 `OnceLock` 共享固定值。
- **`Approval` 三态**：`Never`（只读/计算，从不审批）、`WhenRisky`（有副作用时按 run 级策略）、`Always`（外部通信/破坏性操作，总是审批）。无副作用的 tool 用 `Never`。
- Rust 开发分支提供[工具提交后结束运行](tool-completion.md)，0.9.0 尚无此接口。
- `execute` 返回 `ToolOutput::Immediate(value)` 是最常见的同步结果；另有 `Structured` / `AsyncJob` / `Handoff` 等高级形态。

### ToolError 的失败分类

`ToolError::invalid_input(...)` 用于输入已经明确但不符合 schema 或业务约束的情况，例如缺少字段、字段类型错误或值越界。`ToolError::ambiguity(...)` 用于请求本身存在多个合理解释的情况，此时默认 `next_step = "clarify"`，引导模型向用户澄清而不是猜测或重试。

`ToolError::spec_gap(...)` 用于 SDK 或应用契约缺少必要行为的情况，此时默认 `next_step = "escalate"`，引导模型升级给调用方或 supervising agent。

### 重复失败 Hook

`RuntimeConfig.repeated_failure.threshold` 默认是 `3`。同一个 run 内，当同一个 tool 以同一个 `ErrorKind` 连续累计到阈值时，runtime 会调用 `Hook::on_repeated_failure`，传入 `run_id`、`tool_name`、`error_kind`、`error_history` 和 `count`。Hook 可以返回 `Continue` 继续运行，或返回 `Abort(reason)` 让 run 失败退出。

这个 hook 是应用层介入点，不是内置策略引擎。需要跨子 agent、Supervised Delegation 或多订阅者场景做观察、注入 steering、或统一 abort 时，优先配合 watcher 示例使用。

## 5. 启动 run + 监听事件

```rust
use orchest::events::RuntimeEvent;
use orchest::model::StreamEvent;
use orchest::run::{AgentConfig, AgentRun};
use orchest::tool::registry::ToolRegistry;

let mut registry = ToolRegistry::new();
registry.register(Arc::new(CurrentTimeTool))?;

let config = AgentConfig::builder("assistant", "anthropic/claude-sonnet-4-6")
    .system_prompt("You are a helpful assistant. Use tools when useful.")
    .max_steps(5)
    .build()?;

let (handle, mut rx) = AgentRun::start(config, "What time is it?".into(), model, registry);

while let Some(event) = rx.recv().await {
    if let RuntimeEvent::ModelStreamChunk { delta: StreamEvent::Text { delta } } = event {
        eprint!("{delta}"); // disposable preview on stderr
    }
}
```

`AgentRun::start` 返回 `(RunHandle, EventReceiver)`。事件流是 Orchest 的核心模型——模型输出、tool 调用、审批、预算、子 agent 等都以 `RuntimeEvent` 流出。起步阶段你会关心：

| 事件 | 含义 |
|------|------|
| `RunStarted` | run 开始 |
| `ModelStreamChunk` | 模型流式输出的一段增量（`StreamEvent::Text { delta }` 是文本） |
| `ToolCallStarted` | 模型发起一次 tool 调用 |
| `ToolCallCompleted` | tool 返回结果 |
| `ToolCallFailed` | tool 执行失败（携带结构化 `ToolError`） |
| `ToolCallRetry` | runtime 准备重试 tool 调用（携带 attempt 和上一条错误） |
| `RunCompleted` | run 正常结束，带最终 `output` 与 `stop_reason`（`MaxTokens` 表示输出被截断，消费方应据此续写/重试/报错） |
| `RunFailed` | run 失败 |

完整变体见 [`RuntimeEvent` 的 rustdoc](../../crates/orchest/src/events.rs)。

> 进阶：`RunHandle` 还有 `subscribe_events(capacity)` 可获得额外的事件订阅者（多方观察场景），以及 `inject_message` / `steer` / `abort` 用于运行中干预。起步阶段用 `start` 直接返回的 `rx` 即可。

## 6. 等待完成

本例的工具无需审批。若有即时请求，须在循环中处理。调用 `handle.cancel(orchest::run::Cancellation::user())` 后仍要读完主流。先取[根结果](run-completion.md)，再用消耗句柄的 `wait` 等后台任务退出。这里仅接纳完整非空文本，持久审批等待应转交宿主处理。

```rust
use orchest::{model::StopReason, run::RunOutcome};

let outcome = handle.outcome()?;
handle.wait().await;
match outcome {
    RunOutcome::Completed { output, stop_reason: StopReason::EndTurn } => {
        let text = output.as_str().filter(|t| !t.trim().is_empty()).ok_or("empty or non-text")?;
        println!("{text}");
    }
    RunOutcome::Completed { stop_reason, .. } => return Err(format!("Incomplete: {stop_reason:?}").into()),
    RunOutcome::Failed { .. } => return Err("run failed".into()),
    RunOutcome::Aborted { .. } => return Err("run aborted".into()),
    RunOutcome::WaitingForApproval { .. } => return Err("approval pending".into()),
    _ => return Err("unknown outcome".into()),
}
```

## 7. 完整代码

在自己的项目中，按下面的顺序组装 `src/main.rs`。第 3 节只取配置 provider 的第一段代码。只读检查与条件恢复是独立的可选路径。

```rust
// 第 4 节的工具定义

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 第 3 节的 provider
    // 第 5 节的启动与事件循环
    // 第 6 节的根结果
    Ok(())
}
```

在自己的项目里执行 `cargo run`。在 Orchest 仓库里可以直接运行[完整示例](../../examples/rust/basic_agent_run.rs)。

```bash
ANTHROPIC_API_KEY=sk-... cargo run --example basic_agent_run
```

### 已知模型 ID 的语音调用

在启用 `orchest-provider` 的 `asr` feature 后，直接指定服务和部署 ID。Aliyun 同时支持批量和流式识别，省略服务会产生歧义。

```rust
use orchest_provider::{asr, ProviderConfig};

let cfg = ProviderConfig::new("aliyun", "private/team-a/vNext")
    .with_api_key(std::env::var("DASHSCOPE_API_KEY")?);
let recognizer = asr::build(&cfg, Some("streaming"))?;
```

批量识别使用 `Some("batch")` 和 `transcribe`，流式识别使用 `Some("streaming")` 和 `start_stream`。在 Python 与 Node 中，选择对应的函数就能区分服务。模型 ID 是否可用由服务端决定。已有目录可用于查询和选择默认值。上层应用负责选择部署、切换模型和管理凭据。

合成使用 `orchest_provider::tts::build(&cfg)`。火山 TTS 的资源由 `options.resource_id` 指定，未提供时使用模型字段。说话人由每次合成请求的 voice 指定。Rust 全双工对话使用 `orchest_provider::realtime::build(&cfg)`，传入火山的模型、访问凭据和 `options.app_id`。切换部署时新建会话，旧会话可以独立关闭。

## 8. 下一步

- **进阶示例**（[`examples/rust/`](../../examples/rust/)）：
  - 自定义 Hook：`hook_logging.rs` / `hook_abort.rs` / `hook_modifier.rs`
  - Guardrail：`guardrail_keyword_filter.rs` / `guardrail_output_sanitize.rs`
  - 多模态图片输入：`multimodal_image_input.rs`——`AgentRun::start` 的 `input` 是
    `RunInput`，`RunInput::text(..).with_image(source)` 可在一个 user turn 里携带
    文本 + 图片（`RunInput::from_blocks` 还支持 video/audio，但只接受这四种
    block；`ToolUse`/`ToolResult`/`Thinking`/`MidConvSystem` 会被拒绝）
  - Session 持久化 + 恢复：`session_persist_resume.rs`——run 把执行态写成
    append-only 会话事件日志（`SessionStore` 按 `session_id` 存）；`AgentRun::resume(config, ..)`
    从日志投影出消息历史、step 与预算后原样继续（中断恢复场景），**不**追加任何输入；
    带新问题续会话（follow-up 场景）要用 `AgentRun::resume_with_input(config, RunInput::text("..."), ..)`，
    它先把新输入记为一条 user turn 再继续。`config` 由宿主重新提供并带上 session store
  - Handoff：`handoff_routing.rs` / `handoff_input_filter.rs`
  - Mid-run steering / watcher：`watcher_inject_message.rs` / `watcher_abort_on_pattern.rs`
  - Supervised Delegation：`supervised_delegation.rs`
  - Agent-as-Tool：`agent_as_tool.rs`
- **模式指南**：[Agent Team Patterns](./agent-team-patterns.md)、[Tool Surface Patterns](./tool-surface.md)
- **其他语言**：[SDK · Python](./sdk-python.md)、[SDK · TypeScript](./sdk-typescript.md)

## 可靠用户输入

文件 SQLite 支持可靠写入。宿主负责授权，实例地址只用于防止同名会话删除重建后误投。运行就绪后，按以下方式提交更正。

```rust
use orchest::session::input::{Command, Mode, Submission, InputError};
use orchest::model::{Role, ContentBlock};

let info = handle.reliable_input(None, Command::Inspect).await?;
let work = info.active.ok_or(InputError::Closed)?;
let cmd = Command::Submit(Submission {
    id: "edit-17".into(), role: Role::User,
    mode: Mode::Correction { work },
    content: vec![ContentBlock::Text("只检查第一章".into())],
});
let result = handle.reliable_input(Some(&info.address), cmd.clone()).await?;
```

发送前保存地址和完整命令。断线后用 `session::input::request(store, id, Some(&address), Command::Query("edit-17".into()))` 查询。仅在确认缺失时用原地址和命令重试。离线新提交只允许 `Mode::FollowUp`，宿主通过 `AgentRun::resume` 显式继续。运行失败或取消后，队首仍保留。使用 `Command::Withdraw` 撤回尚未纳入的提交。内联附件按完整内容判重，URL 不足以证明附件身份。

`pending` 或 `InputError::Pending` 表示耐久性待核实。不要换 ID 重投。忙时等原写者释放或改走其句柄；冲突时核对载荷；实例变化时停止重试。已纳入只表示已进入上下文，不证明模型已返回，也不保证外部操作恰好一次。去重覆盖会话保留期。普通即时控制仍不提供持久回执。

### 工具首次调用前暂停

为文件 SQLite 会话设置 `config.durable_approval = Some(orchest::session::approval::Options::new(private_dir, 600_000))`。先创建仅受信 worker 可读写的持久目录，配置 `execution_description` 的授权域、策略版本及各工具版本。用 `Capabilities::of(&config).durable_approval` 检查配置，实际访问仍可能失败。运行时需要审批时，等到 `RequestOpened` 的 kind 为 `durable_tool_approval`，读完流并释放写权。即使丢失通知也能用原数据库找回等待。

```rust
use orchest::session::approval::{inspect, decide, system_clock, Action, Reply};
let report = inspect(&store, "release", system_clock).await?;
// 宿主已鉴权并确认用户选中的 key 与报告中等待的调用完全一致。
let reply = Reply { key: key.clone(), action: Action::Approve, audit: audit_id };
let view = decide(&store, &reply, system_clock).await?;
let fresh = inspect(&store, "release", system_clock).await?;
let (handle, events) = AgentRun::continue_approval(
    config, key, fresh.observation, model, registry,
).await?;
```

宿主保存完整 key 和不含凭据的审计编号。答复本身不会执行工具。同一决定可重试，冲突时重新检查。取消已批准但尚未派发的调用用 Action::Cancel。继续时再提供当前受信配置、注册表和原目录。参数文件包含 Hook 生效后的明文，需限制权限、保护备份，确认结算后由宿主清理。请勿把原始日志当作公开报告。未知结果须核对外部系统，禁止自动重发。该能力限首次派发前，工具内提问、重试及旧等待沿用原语义。
