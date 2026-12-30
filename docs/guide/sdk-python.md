# SDK · Python

Orchest 的 Python SDK 是 PyPI 上的 `orchest-py` 包，导入名 `orchest`（PyO3 绑定到 Rust 核心）。Rust 核心概念见 [quickstart](./quickstart.md)；本文聚焦 Python 用法。

普通任务、带引用的对话和单步决策如何判定成功，见[运行完成指南](run-completion.md)。[0.7.0](../releases/0.7.0.md) 支持在正常结束时校验结构化结果。

已启用持久会话的 [0.8.0](../releases/0.8.0.md) 消费者可在重连后[补读已提交的结果](committed-results.md)。

[0.9.0](../releases/0.9.0.md) 的失败事件和根结果可选带有 [diagnostic](host-diagnostics.md#失败诊断与恢复)。旧事件或原因未知时允许缺省。

需要实时展示时，参考[可撤回的消息预览](../../examples/message-preview/README.md)。

已有请求和回复记录的宿主可按[本地反馈指南](feedback.md)核对覆盖率。采集由宿主启用，配套脚本在仓库中提供。

## 1. 安装

```bash
pip install orchest-py      # 或：uv add orchest-py
```

需要 Python ≥ 3.11。每个平台一个 stable-ABI（`cp311-abi3`）wheel，覆盖 3.11 及以后所有 CPython 版本，不需要 Rust 工具链：

| 平台 | 安装方式 |
| --- | --- |
| Linux x86_64（glibc ≥ 2.28） | 预编译 wheel |
| Linux arm64（glibc ≥ 2.28） | 预编译 wheel |
| macOS arm64 | 预编译 wheel |
| 其他平台（Windows、Intel macOS、musl/Alpine） | pip 回退到 sdist 从源码构建，需要 Rust 工具链 |

Linux wheel 静态链接 OpenSSL，不依赖系统的 `libssl` / `libcrypto`，证书仍从系统 CA 库读取。

> **导入名冲突**：orchest.io 的无关项目 `orchest` 包也导入为 `orchest`。`orchest-py` 不能和它装在同一个环境里，两者会互相覆盖文件。

### 版本

当前发布的 Python SDK 是 PyPI 上的 `orchest-py 0.9.0`。Rust、Python 和 Node 使用同一个发布版本号。[版本对照](../../README.md#choose-your-package-version)

0.9.0 保留默认工具行为。只需读取技能和包内资料时，可以[限制自动注册的工具](skill-permissions.md)。升级与回退前请核对[旧会话和权限要求](../releases/0.9.0.md)。

从 0.4.0 升级请先阅读[运行控制与旧会话恢复说明](../releases/0.5.0.md)。从 0.3.1 升级请参阅 [0.4.0 语音和审批恢复变更](../releases/0.4.0.md)。升级已有会话前请阅读[迁移说明](migration-0.3.0.md)。SDK 0.x 的 minor 版本可能改动 Python API。兼容性变化在 [SDK 更新日志](../../CHANGELOG-SDK.md) 中标为 **Breaking**。预发布版本（如 `0.2.0rc1`）需要显式指定版本或加 `--pre`。

### 从源码构建（贡献者）

开发 Orchest 本身时用 [maturin](https://www.maturin.rs/) 在本地构建扩展：

```bash
pip install maturin
maturin develop          # 或：uvx maturin develop
```

下游项目要跟随未发布的改动时，可直接从 Orchest checkout 构建 editable 包：

```bash
uv add --editable /absolute/path/to/orchest
uv run maturin develop --manifest-path /absolute/path/to/orchest/crates/orchest-py/Cargo.toml
```

## 2. 基础用法

```python
from orchest import Agent

agent = Agent(
    name="assistant",
    model="anthropic/claude-sonnet-4-6",
    system_prompt="You are a helpful assistant with access to tools.",
    api_key_env="ANTHROPIC_API_KEY",
)

events = agent.run("What's the weather in Tokyo?")
```

`Agent(...)` 必填参数：`name`（日志与 handoff 使用的人类可读名称）、`model`（`provider/model` 字符串）、`system_prompt`。常用可选参数：`api_key_env`（也可用 `api_key` 显式传，或 `api_url` 指向自建端点）、`max_tokens`、`budget`、`request_options`、`retry`（`True` 开启推荐模型重试：429/5xx/timeout/流中断，3 次指数退避；默认不重试）。

`run(input, messages=None)` 和 `run_sync(input, messages=None)` 都返回 `list[RuntimeEvent]`（一次性返回事件列表，不是流式 generator）。`messages` 是多轮历史（session 快照同款 serde 形状），经 `AgentRun::start_with_messages` 带入；`run_stream(input, on_event, messages=None)` 同理。事件 `run_completed.stop_reason` 标记完成原因：`"MaxTokens"` 表示输出被截断，消费方应续写/重试/报错，而非直接使用。

要交付完整文本，请参考 [README 的可执行示例](../../README.md#quick-start)。取消后仍应读完事件、取得根结果，再关闭资源。提前退出循环仅适合放弃结果的场合。取消无法撤销已发生的外部操作。

### 0.3.0 异步运行与本地恢复

宿主需要边接收事件边处理审批时，用 `await agent.start_run(input)` 返回的 `Run`。在 `async with run` 内用 `async for` 读取事件。收到 `approval_requested` 时，按 `request_id` 调用 `await run.respond(request_id, {"decision": "approve"})`，也可拒绝或提供结构化答案。用 `run.capabilities()` 查询当前运行的能力。

读完事件后，`await run.wait()` 返回根运行的 `run_completed`、`run_failed` 或 `run_aborted`。如果进入[首次派发前持久审批](#首次派发前持久审批)，则返回 `request_opened`，审批仍待处理。过早等待会返回 `AgentError`，其 `code` 为 `run_events_pending`，之后仍可继续读。用 `run.cancel()` 请求取消后可以读到终止事件。退出上下文或调用 `await run.aclose()` 会释放接收器并等待运行清理。

配置本地会话时，将 `{"sqlite_path": "/path/to/sessions.sqlite", "session_id": "example"}` 作为 `start_run` 的关键字参数 `session`。重建 Agent 和工具后，用 `await agent.resume_session(session)` 恢复，或传入第二个参数追加新用户输入。SQLite 存储由宿主管理。同一数据库中的同一 Session 同时只允许一个写入者。占用时收到 `session_writer_conflict`，已有会话重复新建时收到 `session_already_exists`。

原有 `run`、`run_sync`、`run_stream` 的成功调用和返回形状沿用 0.2。单个 Agent 的全部运行入口共用一个占用槽，重叠启动返回 `run_active`。完整流程见 [异步审批与恢复示例](../../examples/python/agents/async_run.py)。

### 本地 Session 证据

在宿主管理的独立 SQLite 文件中记录模型尝试的元数据。新建或恢复运行时，用 `session["evidence"]` 显式开启。默认关闭，每次恢复都需要重新选择。

```python
from orchest import EvidenceStore

store = await EvidenceStore.open("/path/to/evidence.sqlite")
session = {"sqlite_path": "/path/to/sessions.sqlite", "session_id": "example"}

async with await agent.start_run("Summarize this session", session={**session, "evidence": store}) as run:
    async for event in run:
        pass
    await run.wait()

reader = await store.authorize(**session)
cursor = None
while True:
    page = await reader.read(cursor, limit=16)
    for record in page["records"]:
        print(record["attempt_id"], record["kind"])
    cursor = page["next_cursor"]
    if cursor is None:
        break
```

开始记录包含尝试 ID、运行 ID、步骤、尝试序号、用途、provider 和 model。结束记录包含同一尝试 ID、运行 ID、步骤和结果（`returned`、`adapter_error` 或 `cancelled`）。用 `attempt_id` 跨页关联，尚无结束记录时结果为未知。分页按原始记录推进，筛选后可以返回空页，直到 `next_cursor` 为 `None` 才结束。

`invalid_records`、`expired_records` 和 `observed_drops` 描述可观测的证据缺口。丢弃数来自当前打开的证据库对象，重启后无法补计之前的丢弃。删除会话、同名重建、替换 Session 数据库文件或撤销后，已有句柄返回 `evidence_session_unavailable`。页大小超过 1–64 返回 `evidence_invalid_page_size`，无效或来自其他句柄的游标返回 `evidence_invalid_cursor`。

### GIL 行为

`run()` / `run_sync()` 在 Rust run loop 执行期间使用 `py.detach()` 释放 Python GIL；长时间 model call、Rust tool、MCP tool、skill tool 不会因为 Python 调用线程持有 GIL 而阻塞其它 Python 线程。返回事件列表转换成 Python dict/list 时会短暂重新持有 GIL。

`run_stream(input, on_event)` 在后台线程运行 Rust agent；调用线程只在把单个事件转换为 dict 并执行 `on_event(event)` 时持有 GIL，等待新事件时会释放 GIL。`on_event` 是用户 Python callback；如果它自己执行长时间 CPU-bound Python 代码，它会按普通 Python 规则占用 GIL。

Python 注册的 tool callback 必须在持有 GIL 时执行，因为它运行用户 Python 代码。同步 callback 的耗时由用户代码决定；异步 callback 返回 coroutine 时，binding 会在后台线程中运行 coroutine，并在等待结果时释放调用线程的 GIL。

示例见 [`examples/python/gil_behavior.py`](../../examples/python/gil_behavior.py)。

## 3. 注册 tool

最常用的是 `@agent.tool` 装饰器——函数的 docstring 作为 description，参数名/类型推断出 input schema：

```python
@agent.tool
def get_weather(city: str) -> dict:
    """Get the current weather for a city."""
    return {"city": city, "temperature": 22, "condition": "sunny"}
```

也可以显式注册：

```python
agent.register_tool(get_weather, approval="never")   # "never" | "when_risky" | "always"
```

### v0.9.9 迁移说明

`requires_approval` 参数已移除；使用 `approval="always"` 表达必须审批，使用 `approval="never"` 表达不审批。`approval_mode="side_effect_only"` 也已移除；用默认 `approval_mode="per_tool"`，并在有副作用的 tool metadata 上设置 `approval="when_risky"` 与 `side_effect=True`。

异步 tool（长任务轮询）返回 `{"async_job": {...}}` 形状，见 [`examples/python/agents/async_tool.py`](../../examples/python/agents/async_tool.py)。

## 4. 原子下游 API

[阿里云 Qwen Audio 3.1 语音输入示例](aliyun-asr.md)介绍 Message 的中间结果、润色、热词与多语种配置。

使用已有协议的新部署时，给 `transcribe` 或 `start_asr_stream` 同时传入 `provider` 和 `model`。例如将下方流式识别的模型换成账号下的 `private/team-a/vNext`，无需先更新本地目录。省略 `model` 仍使用原默认值。火山流式识别默认沿用 `bigmodel`，也可指定 [`seed-asr-realtime-2.0` 使用新版 JSON 接口](volcengine-realtime-asr.md)。

不需要 agent loop 时，可直接使用 completion、结构化判断、一次性 ASR 和 realtime ASR：

```python
import asyncio
from pathlib import Path

from orchest import complete, decide, start_asr_stream, transcribe

text = complete(
    model="deepseek/deepseek-flash",
    user="用一句话概括这段录音",
    api_key_env="DEEPSEEK_API_KEY",
)

decision = decide(
    model="openrouter/~typesafe/jev-latest",
    state={"message": "I was charged twice"},
    questions={
        "urgent": {"type": "boolean", "instructions": "Is this urgent?"},
        "team": {
            "type": "choice",
            "instructions": "Route the case",
            "criteria": {"billing": "Payment issues", "support": "Product help"},
        },
    },
    api_key_env="OPENROUTER_API_KEY",
)
if decision["answers"]["urgent"]["probability"] >= 0.8:
    print("escalate")

transcript = transcribe(
    Path("voice.m4a").read_bytes(),
    format="m4a",
    api_key_env="DASHSCOPE_API_KEY",
)

def on_event(event) -> None:
    if event["kind"] == "draft":
        print("…", event["text"])            # 临时结果，同段下一条会整段替换
    elif event["kind"] == "stable":
        print("✓", event["text"])            # 已确认文稿；update 为 append 或 snapshot
    elif event["kind"] == "turn":
        print("turn", event["segment_id"])   # 一轮说完，可交给业务或 Agent

async def realtime() -> None:
    stream = await start_asr_stream(
        format="pcm",
        sample_rate=16_000,
        provider="aliyun",
        model="qwen-audio-3.1-asr-flash-streaming",
        context=[{"role": "user", "text": "Emile，Orchest，Murmur"}],
        api_key_env="DASHSCOPE_API_KEY",
        on_event=on_event,
    )
    await stream.send_audio(Path("chunk.pcm").read_bytes())
    stream.finish()
    await stream.wait()

asyncio.run(realtime())
```

`decide` 一次提交共享 `state` 和按 ID 索引的多个问题。问题类型为 `boolean`、`choice`、
`score`；结果保持 snake_case。`confidence`、概率分布、usage 等可选字段未返回时不会补默认值。
完整客服路由示例见 [`examples/python/providers/decisions.py`](../../examples/python/providers/decisions.py)。

`provider` 只写厂商名（如 `"deepgram"`），模型用独立的 `model` 参数；`provider/model` 合写会被拒绝。
两者都省略时，一次性识别使用 aliyun 的 `qwen-audio-3.0-asr-flash`，realtime 使用 aliyun 在目录里的默认流式模型
（目前是 `qwen-audio-3.1-asr-flash-streaming`，与只给 `provider="aliyun"` 时相同）；只给 `provider` 时，一次性识别只在该厂商的一次性模型里选默认，realtime 只在流式模型里选。厂商只有另一类模型时报 `UnsupportedOperation` 并指明该用哪个接口；有多个候选且没有默认时，报错列出可选的 `model`。

realtime 事件按 [ADR-0006](../adr/0006-voice-session-model.md) 的语音模型带 `kind`：

| `kind` | 含义 | 字段 |
|---|---|---|
| `draft` | 临时结果，同段下一条整段替换 | `text`、`segment_id` |
| `stable` | 已确认文稿 | `text`、`segment_id`、`update`（`append` / `snapshot`） |
| `turn` | 一轮说话结束 | `segment_id`（它结束的那段 stable） |
| `session_started` / `route_selected` / `session_closed` | 会话生命周期 | — |
| `error` | provider 错误；`fatal` 为真时 `wait()` 也会抛出 | `code`、`message`、`fatal`、`operation`（回应 `finalize()` 时为 `"finalize"`）、`upstream`（上游自己的错误码等，没有时为 `None`） |
| `extras` | 厂商特有数据 | `data` |

端侧 VAD 检测到停顿后调用 `await stream.finalize()`：要求 provider 尽快定稿并给出 `turn`，会话保持打开，
可以继续 `send_audio`。`finalize()` 返回只表示请求已提交，结果看随后的事件：一个 `turn`，或一个
`operation == "finalize"`、`fatal` 为假的 `error`。上游超时时之后流仍可用；上游报错或会话先结束时，
这条回执之后会话也随之结束（上游报错时紧跟一条 `fatal` 的 `error`，`wait()` 会抛出）。不支持的模型会同步抛出
`code == "unsupported_option"` 的 `ModelError`，不发送；会话已结束时调用也会抛出。
`finish()` 关闭输入并结束会话。

`on_event` 必须是同步 callback；返回 coroutine 或抛出异常会终止输入，
并由 `wait()` 抛出原始异常。

### 生成图片、视频和音乐

把服务接受的完整模型 ID 传给 `model`。火山图片和视频分别使用 `output="image"` 和 `output="video"`。MiniMax 音乐使用 `provider="minimax"` 和 `output="music"`。

```python
import asyncio
import os
from orchest import generate

result = asyncio.run(generate(
    provider="volcengine", model=os.environ["ARK_VIDEO_MODEL"], output="video",
    prompt="雪落在松枝上", api_key_env="ARK_API_KEY", timeout_ms=300_000,
))
for asset in result["assets"]:
    if asset["role"] == "primary" and asset["kind"] == "url":
        print(asset["media_type"], asset["url"])
```

`generate` 只提交一次，默认最多等待 300 秒。视频末帧的角色是 `preview`。超时或取消协程只停止本地等待，上游任务可能继续运行。该入口无法恢复未取回的任务，再次调用会提交新任务。


### 先检查，再显式继续

从 0.3.0 起，读取已有 SQLite 文件无需创建 Agent、注册工具或提供密钥。示例在异步函数内运行。找回原回答请[只读补读](committed-results.md)。下例限于已完成的纯文本会话，无工具和待审批请求。宿主核对报告并明确要求新一轮后，才使用已配置的 agent。示例只检查根状态，交付前还要检查停止原因和正文。

```python
from orchest import inspect_session

session = {"sqlite_path": "sessions.sqlite", "session_id": "example"}
report = await inspect_session(session)
print(report["terminal"], report["configuration"])
observed = report["observation"]
if (continue_requested and observed and report["open_step"] is None
        and report["terminal"] and report["terminal"]["kind"] == "completed"
        and not report["usage"]["needs_reconciliation"]):
    async with await agent.resume_session({**session, "observation": observed}, "继续") as run:
        async for _ in run:
            pass
        end = await run.wait()
        print(end["type"], end.get("stop_reason"))
```

报告仅包含元数据。旧日志的 observation 可能为空，请勿将空值作为继续授权。观察过期返回 `session_stale_observation`，应重新检查。写者占用返回 `session_writer_conflict`。首次启动和恢复都可用 description 提供工具版本、授权域和策略修订，缺失时历史许可不会跨启动复用。配置比较逐项返回 `not_compared`、`unknown`、`same` 或 `changed`。详见 [读取与权限边界](quickstart.md)。

## 5. 消费事件

从 0.3.0 起，`run_failed` 的 `kind` 为 `ContextWindowExceeded` 时，本次运行因上下文超窗终止。运行时不会自动重试同一输入或执行该响应中的工具。请缩短输入或选择更大窗口的模型后再发起运行。

`run()` 返回的列表里每个 event 是带 `"type"` 字段的 dict：

```python
for event in agent.run("What's the weather in Tokyo?"):
    if event["type"] == "model_stream_chunk":
        delta = event["delta"]
        text = delta.get("Text") if isinstance(delta, dict) else None
        if isinstance(text, dict) and isinstance(text.get("delta"), str):
            print(text["delta"], end="")
```

以上代码演示从已收集的事件中提取预览。非文本增量会跳过。预览可能含已放弃的尝试，不能拼接成最终回答。需要实时显示或控制时使用[异步运行](run-controls.md)。

## 6. Event type 速查

来自 `python/orchest/__init__.pyi`：

```
run_started            model_call_started      model_stream_chunk
model_call_completed   tool_call_started       tool_call_update
tool_call_completed    tool_call_failed        async_tool_started
async_tool_progress    async_tool_completed    skill_content_read
approval_requested     approval_granted        approval_denied
budget_warning         runtime_warning         skill_dependency_error
skill_missing_capabilities  skill_load_warning  context_compacted
child_run_event        sub_agent_started       sub_agent_completed
sub_agent_failed       run_restarted           run_completed
run_failed
```

## 7. 异常

绑定层把内部错误转成 Python 异常（见 `python/orchest/exceptions.pyi`）：

- `AgentError`（基类，带可选 `code`）
- `BudgetExceededError`
- `ApprovalDeniedError`
- `ModelError`
- `ToolError`
- `SkillError`

## 8. 类型提示

完整签名与 TypedDict 见类型存根 [`python/orchest/__init__.pyi`](../../python/orchest/__init__.pyi)，覆盖 `Agent`、`BudgetOptions`、`RequestOptions`、`RuntimeEvent` 等。

## Speech synthesis

`orchest-py` 0.9.0 uses Rust Orchest 0.9.0 for TTS. Pass a provider,
its voice ID, and an audio format. Omit `model` to use the provider default.
MiniMax defaults to `speech-2.8-hd`. Select `speech-2.8-turbo` explicitly for Turbo.
For Volcengine, use
`provider_options={"resource_id": "seed-tts-2.0"}` with a compatible voice.

```python
from orchest import start_tts_duplex, stream_synthesize, synthesize

config = {"provider": "minimax", "voice": "English_expressive_narrator", "format": "mp3"}
result = await synthesize("Hello.", **config)
assert isinstance(result["audio"], bytes)

async with await stream_synthesize("Hello again.", **config) as stream:
    async for event in stream:
        if event["kind"] == "audio":
            play(event["audio"])
    usage = await stream.usage()
```

For duplex TTS, use `async with await start_tts_duplex(**config) as stream`.
Run one task to consume `async for event in stream` while another calls
`append(text)`, `flush()`, `cancel()` or `close()`. Flush submission and
completion produce `flush_accepted` and `flushed` events with the same
`context_id` and `flush_id`. Closing drains remaining audio. The async context
releases the stream if the consumer exits early or raises. Fatal provider
failures raise `ModelError` with the provider error code.

| Provider | One-shot | Stream complete text | Duplex, Flush, cancel |
| --- | --- | --- | --- |
| Aliyun CosyVoice | Yes | Yes | Yes |
| Volcengine | Yes | Yes | Yes |
| MiniMax | Yes | Yes | Yes |

For [native word timestamps](tts-words.md), pass `{"require_capabilities":["words"]}`
in the duplex request options. The optional `words` event identifies the audio
chunk that starts its timeline.

Read `usage` on the result or call `await stream.usage()` after draining.
Provider-reported amounts take precedence. Locally counted characters are
Unicode scalar values, listed separately from provider billable characters.
Cost is an estimate when a matching published rate is available. Unknown
values are `None`.

For private WSS endpoints, `provider_options.ca_cert_pem` accepts an
additional CA certificate in PEM format. The connection still verifies TLS
and the endpoint hostname.

## 可靠输入与断线重试

对已启动的文件 SQLite 运行检查 `run.capabilities()["reliable_input"]`。在宿主侧保存完整请求和实例地址，再发送。

```python
from orchest import reliable_input

info = (await run.reliable_input({"command": "inspect"}))["receipt"]
address = info["address"]
req = {"address": address, "command": {"submit": {
    "id": "next-17", "role": "user", "mode": "follow_up",
    "content": [{"Text": "检查下一章"}],
}}}
result = await run.reliable_input(req)
# 断线后用已保存的地址查询
state = await reliable_input(session, {"address": address, "command": {"query": "next-17"}})
if state.get("error") == "missing":
    result = await reliable_input(session, req)
```

更正使用 `{"correction": {"work": info["active"]}}`，只适用于活动工作。撤回用 `{"withdraw": "next-17"}` 替换 command。离线追加不会启动模型，前项失败或取消后通过 `await agent.resume_session(session)` 继续。遇到 busy 等待原写者，conflict 或 stale 停止自动重试，unsupported 表示后端不支持。error 为 pending 或 receipt.pending 为真时保留原请求并稍后查询。

### 首次派发前持久审批

0.4.0 的声明遗漏了持久审批等待分支。以下示例使用 [0.5.0](../releases/0.5.0.md) 修正后的声明。消费完事件后，`wait()` 返回根运行的完成、失败、取消或持久审批等待。只有最后一种需要查询持久审批记录。即时审批在事件流中处理。

给需要审批的 probe 工具注册 `approval="always"`，按[目录和权限要求](quickstart.md#工具首次调用前暂停)预备 private_dir。下例假定单个等待且宿主已核实用户授权。

```python
from orchest import approval_session

session = {"sqlite_path": db, "session_id": "release"}
options = {"directory": private_dir, "ttl_ms": 600000}
cfg = {**session, "durable_approval": options, "description": {
    "tools": {"probe": "v1"}, "authorization_domain": "org", "policy_revision": "p1"}}
async with await agent.start_run("publish", session=cfg) as run:
    async for event in run:
        pass
    end = await run.wait()
    if end["type"] != "request_opened":
        raise RuntimeError(f"expected approval pause, got {end['type']}")
    assert end["request"]["kind"] == "durable_tool_approval"

view, = (await approval_session(session))["report"]["approvals"]
assert view["stage"] == "waiting"
key = view["key"]
reply = {"key": key, "action": "approve", "audit": audit_id}
answer = await approval_session(session, reply)
if "error" in answer:
    raise RuntimeError(answer["error"])
fresh = (await approval_session(session))["report"]
continued = await agent.resume_session({**cfg, "observation": fresh["observation"],
    "durable_approval": {**options, "key": key}})
```

保存完整 key，可离线重试同一决定或提交 deny、cancel。答复后重新检查，用受信 agent 接管并照常消费和关闭 continued。busy 时等待写权释放，pending 或 unconfirmed 时先核实存储，unknown 需查询外部结果，切勿重派。暂停不能用 run.respond 放行。
