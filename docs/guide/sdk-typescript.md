# SDK · TypeScript

Orchest 的 TypeScript SDK 是 npm 上的 `orchest-sdk` 包（napi-rs 绑定到 Rust 核心）。Rust 核心概念见 [quickstart](./quickstart.md)；本文聚焦 TS/Node 用法。

普通任务、带引用的对话和单步决策如何判定成功，见[运行完成指南](run-completion.md)。[0.7.0](../releases/0.7.0.md) 支持在正常结束时校验结构化结果。

已启用持久会话的 [0.8.0](../releases/0.8.0.md) 消费者可在重连后[补读已提交的结果](committed-results.md)。

[0.9.0](../releases/0.9.0.md) 的失败事件和根结果可选带有 [diagnostic](host-diagnostics.md#失败诊断与恢复)。旧事件或原因未知时允许缺省。

需要实时展示时，参考[可撤回的消息预览](../../examples/message-preview/README.md)。

已有请求和回复记录的宿主可按[本地反馈指南](feedback.md)核对覆盖率。采集由宿主启用，配套脚本在仓库中提供。

## 1. 安装

```bash
npm install orchest-sdk
```

需要 Node ≥ 18。`orchest-sdk` 只含 JavaScript 和类型声明；原生插件在按平台拆分的包里（`orchest-sdk-linux-x64-gnu`、`orchest-sdk-linux-arm64-gnu`、`orchest-sdk-darwin-arm64`），作为 `optionalDependencies` 由 npm 只下载当前平台那一个，不需要 Rust 工具链：

| 平台 | 支持 |
| --- | --- |
| Linux x86_64（glibc ≥ 2.28） | 预编译插件 |
| Linux arm64（glibc ≥ 2.28） | 预编译插件 |
| macOS arm64 | 预编译插件 |
| 其他平台（Windows、Intel macOS、musl/Alpine） | 不支持：加载时报错，错误信息给出当前平台和支持的平台列表 |

用 `--omit=optional`（或 `--no-optional`）安装会跳过平台包，加载时报错提示重新安装。Linux 插件静态链接 OpenSSL，不依赖系统的 `libssl` / `libcrypto`，证书仍从系统 CA 库读取。

### 版本

当前发布的 Node SDK 是 npm 上的 `orchest-sdk 0.9.0`。Rust、Python 和 Node 使用同一个发布版本号。[版本对照](../../README.md#choose-your-package-version)

0.9.0 保留默认工具行为。只需读取技能和包内资料时，可以[限制自动注册的工具](skill-permissions.md)。升级与回退前请核对[旧会话和权限要求](../releases/0.9.0.md)。

从 0.4.0 升级请先阅读[运行控制与旧会话恢复说明](../releases/0.5.0.md)。从 0.3.1 升级请参阅 [0.4.0 语音和审批恢复变更](../releases/0.4.0.md)。升级已有会话前请阅读[迁移说明](migration-0.3.0.md)。SDK 0.x 的 minor 版本可能改动 TypeScript API。兼容性变化在 [SDK 更新日志](../../CHANGELOG-SDK.md) 中标为 **Breaking**。预发布版本在 `next` dist-tag 下（`npm install orchest-sdk@next`）。

### 从源码构建（贡献者）

开发 Orchest 本身时从源码构建原生插件：

```bash
npm install
npm run build:native     # napi build，生成仓库根目录的 orchest_node.<platform>.node
npm test
```

加载器优先使用仓库根目录里本地构建的插件，其次才找平台包。要在另一个本地项目里试未发布的改动，打包后安装两个 tarball：

```bash
cd /absolute/path/to/orchest
npm run pack:local       # 构建插件，打包到 target/npm-pack/
cd /absolute/path/to/downstream
npm install /absolute/path/to/orchest/target/npm-pack/*.tgz
```

### 运行示例

`examples/typescript/` 下的示例是 CommonJS 风格的 `.ts`（`declare` + `require`，与本包 `"type": "commonjs"` 一致），
Node ≥ 22.18 可直接执行（内建 type stripping）：

```bash
npm run build:native                                   # 原子 API 示例走 js/index.js，需要仓库根目录的插件
OPENROUTER_API_KEY=sk-or-... node examples/typescript/providers/decisions.ts
```

`examples/typescript/agents|streaming|basic.ts` 直接从 `target/debug` 取原生插件，先跑 `cargo build -p orchest-node`。
Node < 22.18 需要自备 TS runner，例如 `npx tsx examples/typescript/providers/decisions.ts`（tsx 也能直接跑这些示例）。

`import { decide } from "orchest-sdk"` 在 ESM/TS 工程里同样可用（具名导出已声明），示例用 `require` 只是为了能在本仓库零依赖直接执行。

## 2. 基础用法

```typescript
import { Agent } from "orchest-sdk";

const agent = new Agent({
  name: "assistant",
  model: "anthropic/claude-sonnet-4-6",
  systemPrompt: "You are a helpful assistant with access to tools.",
  apiKeyEnv: "ANTHROPIC_API_KEY",
});

const events = await agent.runSync("What's the weather in Tokyo?");
```

必填构造参数：`name`（日志与 handoff 使用的人类可读名称）、`model`（`provider/model`）、`systemPrompt`。常用可选参数：`apiKeyEnv`（或显式 `apiKey`、自建端点 `apiUrl`）、`maxTokens`、`budget`、`requestOptions`、`retry`（`true` 开启推荐模型重试：429/5xx/timeout/流中断，3 次指数退避；默认不重试）。

`runSync(input, messages?)` 返回 `Promise<RuntimeEvent[]>`。用 `await` 取得事件列表。`messages` 提供多轮历史，格式与 Session 快照相同。`runStream(input, onEvent, messages?)` 也可传入历史。若 `run_completed.stop_reason` 为 `"MaxTokens"`，输出已截断，不能作为完整文本交付。

要交付完整文本，请参考 [README 的可执行示例](../../README.md#quick-start)。取消后仍应读完事件、取得根结果，再关闭资源。提前退出循环仅适合放弃结果的场合。取消无法撤销已发生的外部操作。

### 0.3.0 异步运行与本地恢复

用 `await agent.startRun(input)` 启动运行，用 `for await (const event of run)` 消费事件。收到 `approval_requested` 时，按 `event.request_id` 调用 `await run.respond(event.request_id, { decision: "approve" })`，也可拒绝或提供结构化答案。用 `run.capabilities()` 查询目标运行的能力。

读完事件后，`await run.wait()` 返回根运行的 `run_completed`、`run_failed` 或 `run_aborted`。如果进入[首次派发前持久审批](#首次派发前持久审批)，则返回 `request_opened`，审批仍待处理。过早等待会返回 `RunError`，其 `code` 为 `run_events_pending`，之后仍可继续消费。调用 `run.cancel()` 后仍可读到终止事件。提前退出循环时，迭代器会关闭并清理运行，也可显式调用 `await run.close()`。

持久化运行用 `agent.startRun(input, undefined, { sqlitePath, sessionId })`。重建 Agent 和工具后，调用 `agent.resumeSession(session)` 恢复，或用 `agent.resumeSession(session, input)` 追加用户输入。同一数据库中的同一 Session 同时只允许一个写入者，冲突返回 `session_writer_conflict`，已有会话重复新建返回 `session_already_exists`。

`runSync` 和 `runStream` 沿用 0.2 的返回形状。所有运行入口共用同一 Agent 占用槽，重叠启动返回 `run_active`。完整流程见 [异步审批与恢复示例](../../examples/typescript/agents/async_run.ts)。

### 本地 Session 证据

在宿主管理的独立 SQLite 文件中记录模型尝试的元数据。新建或恢复运行时，用 `session.evidence` 显式开启。默认关闭，每次恢复都需要重新选择。

```typescript
import { EvidenceStore } from "orchest-sdk";

const store = await EvidenceStore.open("/path/to/evidence.sqlite");
const session = { sqlitePath: "/path/to/sessions.sqlite", sessionId: "example" };
const run = await agent.startRun("Summarize this session", undefined, { ...session, evidence: store });

try {
  for await (const event of run) {
    // Handle runtime events here.
  }
  await run.wait();
} finally {
  await run.close();
}

const reader = await store.authorize(session.sqlitePath, session.sessionId);
let cursor: string | null = null;
do {
  const page = await reader.read(cursor, 16);
  for (const record of page.records) {
    console.log(record.attempt_id, record.kind);
  }
  cursor = page.next_cursor;
} while (cursor !== null);
```

开始记录包含尝试 ID、运行 ID、步骤、尝试序号、用途、provider 和 model。结束记录包含同一尝试 ID、运行 ID、步骤和结果（`returned`、`adapter_error` 或 `cancelled`）。用 `attempt_id` 跨页关联，尚无结束记录时结果为未知。分页按原始记录推进，筛选后可以返回空页，直到 `next_cursor` 为 `null` 才结束。

`invalid_records`、`expired_records` 和 `observed_drops` 描述可观测的证据缺口。丢弃数来自当前打开的证据库对象，重启后无法补计之前的丢弃。删除会话、同名重建、替换 Session 数据库文件或撤销后，已有句柄返回 `evidence_session_unavailable`。页大小超过 1–64 返回 `evidence_invalid_page_size`，无效或来自其他句柄的游标返回 `evidence_invalid_cursor`。

## 3. 注册 tool

**带执行函数**（最常用）——`registerToolWithHandler` 的 handler 在模型调用该 tool 时执行并返回结果：

```typescript
agent.registerToolWithHandler(
  "get_weather",
  "Get the current weather for a city",
  { type: "object", properties: { city: { type: "string" } }, required: ["city"] },
  (input) => ({ city: input.city, temperature: 22, condition: "sunny" }),
  { approval: "never" },   // "never" | "whenRisky" | "always"
);
```

**仅声明 schema**——`registerTool` 只注册 tool 的 schema（执行由调用方在别处处理）：

```typescript
agent.registerTool({
  name: "get_weather",
  description: "Get the current weather for a city",
  inputSchema: {
    type: "object",
    properties: { city: { type: "string" } },
    required: ["city"],
  },
});
```

用 `registerAgentTool(name, description, childAgent, inputKey?)` 委派给已配置的子 Agent。默认输入键是 `question`。用 `registerWriteFileTool(approval?)` 注册 Rust 内建 `write_file` 工具，默认审批模式为 `always`，输入为 `path` 与 UTF-8 文本 `content`。

### v0.9.9 迁移说明

`requiresApproval` 选项已移除；使用 `approval: "always"` 表达必须审批，使用 `approval: "never"` 表达不审批。`approvalMode: "sideEffectOnly"` 也已移除；使用默认 `approvalMode: "perTool"`，并在有副作用的 tool 上设置 `approval: "whenRisky"` 和 `sideEffect: true`。

## 4. 原子下游 API

[阿里云 Qwen Audio 3.1 语音输入示例](aliyun-asr.md)介绍 Message 的中间结果、润色、热词与多语种配置。

使用已有协议的新部署时，给 `transcribe` 或 `startAsrStream` 同时传入 `provider` 和 `model`。例如将下方流式识别的模型换成账号下的 `private/team-a/vNext`，无需先更新本地目录。省略 `model` 仍使用原默认值。火山流式识别默认沿用 `bigmodel`，也可指定 [`seed-asr-realtime-2.0` 使用新版 JSON 接口](volcengine-realtime-asr.md)。

completion、结构化判断、一次性 ASR 和 realtime ASR 都可绕过 agent loop 直接调用：

```typescript
import { readFile } from "node:fs/promises";
import { complete, decide, startAsrStream, transcribe } from "orchest-sdk";

const text = await complete({
  model: "deepseek/deepseek-flash",
  user: "用一句话概括这段录音",
  apiKeyEnv: "DEEPSEEK_API_KEY",
});

const decision = await decide({
  model: "openrouter/~typesafe/jev-latest",
  state: { message: "I was charged twice" },
  questions: {
    urgent: { type: "boolean", instructions: "Is this urgent?" },
    team: {
      type: "choice",
      instructions: "Route the case",
      criteria: { billing: "Payment issues", support: "Product help" },
    },
  },
  apiKeyEnv: "OPENROUTER_API_KEY",
});
if (decision.answers.urgent.type === "boolean" && decision.answers.urgent.probability >= 0.8) {
  console.log("escalate");
}

const transcript = await transcribe(await readFile("voice.m4a"), {
  format: "m4a",
  apiKeyEnv: "DASHSCOPE_API_KEY",
});

const stream = await startAsrStream(
  {
    format: "pcm",
    sampleRate: 16_000,
    provider: "aliyun",
    model: "qwen-audio-3.1-asr-flash-streaming",
    context: [{ role: "user", text: "Emile，Orchest，Murmur" }],
    apiKeyEnv: "DASHSCOPE_API_KEY",
  },
  (event) => {
    switch (event.kind) {
      case "draft": // 临时结果，同段下一条会整段替换
        console.log("…", event.text);
        break;
      case "stable": // 已确认文稿；update 为 append 或 snapshot
        console.log("✓", event.text);
        break;
      case "turn": // 一轮说完，可交给业务或 Agent
        console.log("turn", event.segment_id);
        break;
    }
  },
);
await stream.sendAudio(await readFile("chunk.pcm"));
stream.finish();
await stream.wait();
```

`decide` 一次提交共享 `state` 和按 ID 索引的 `boolean`、`choice`、`score` 问题。
响应字段保持 snake_case；`confidence`、概率分布和 usage 未返回时保持缺失。
完整客服路由示例见 [`examples/typescript/providers/decisions.ts`](../../examples/typescript/providers/decisions.ts)。

`provider` 只写厂商名（如 `"deepgram"`），模型用独立的 `model` 选项；`provider/model` 合写会被拒绝。
两者都省略时，一次性识别使用 aliyun 的 `qwen-audio-3.0-asr-flash`，realtime 使用 aliyun 在目录里的默认流式模型
（目前是 `qwen-audio-3.1-asr-flash-streaming`，与只给 `provider="aliyun"` 时相同）；只给 `provider` 时，一次性识别只在该厂商的一次性模型里选默认，realtime 只在流式模型里选。厂商只有另一类模型时报 `UnsupportedOperation` 并指明该用哪个接口；有多个候选且没有默认时，报错列出可选的 `model`。

realtime 事件是按 `kind` 区分的联合类型 `AsrStreamEvent`（[ADR-0006](../adr/0006-voice-session-model.md)）：
`draft`（临时结果）、`stable`（已确认文稿，带 `update: "append" | "snapshot"`）、`turn`（一轮说完，
`segment_id` 指向它结束的 stable）、`session_started` / `route_selected` / `session_closed`、`error`
（`code`、`message`、`fatal`、`operation`、`upstream`；回应 `finalize()` 时 `operation` 为 `"finalize"`，`upstream` 是上游自己的错误码等，没有时为 `null`）和 `extras`（厂商特有数据）。字段保持 snake_case。

端侧 VAD 检测到停顿后调用 `await stream.finalize()`：要求 provider 尽快定稿并给出 `turn`，会话保持打开，
可以继续 `sendAudio`。`finalize()` resolve 只表示请求已提交，结果看随后的事件：一个 `turn`，或一个
`operation === "finalize"`、`fatal` 为假的 `error`。上游超时时之后流仍可用；上游报错或会话先结束时，
这条回执之后会话也随之结束（上游报错时紧跟一条 `fatal` 的 `error`，`wait()` 会拒绝）。不支持的模型会以
`code === "unsupported_option"` 的 `ProviderError` 拒绝，不发送；会话已结束时调用也会拒绝。
`finish()` 关闭输入并结束会话。

event callback 必须同步返回；返回 Promise 或抛出异常会终止输入，
并由 `wait()` 抛出原始异常。

### 生成图片、视频和音乐

把服务接受的完整模型 ID 传给 `model`。火山图片和视频分别使用 `output: "image"` 和 `output: "video"`。MiniMax 音乐使用 `provider: "minimax"` 和 `output: "music"`。

```typescript
import { generate } from "orchest-sdk";

const controller = new AbortController();
const result = await generate({
  provider: "volcengine", model: process.env.ARK_VIDEO_MODEL!, output: "video",
  prompt: "雪落在松枝上", apiKeyEnv: "ARK_API_KEY", timeoutMs: 300_000,
  signal: controller.signal,
});
for (const asset of result.assets) {
  if (asset.role === "primary" && asset.kind === "url") {
    console.log(asset.media_type, asset.url);
  }
}
```

`generate` 只提交一次，默认最多等待 300 秒。视频末帧的角色是 `preview`。超时或调用 `controller.abort()` 只停止本地等待，上游任务可能继续运行。该入口无法恢复未取回的任务，再次调用会提交新任务。


### 先检查，再显式继续

从 0.3.0 起，读取已有 SQLite 文件无需创建 Agent、注册工具或提供密钥。示例在异步函数内运行。找回原回答请[只读补读](committed-results.md)。下例限于已完成的纯文本会话，无工具和待审批请求。宿主核对报告并明确要求新一轮后，才使用已配置的 agent。示例只检查根状态，交付前还要检查停止原因和正文。

```typescript
import { inspectSession } from "orchest-sdk";

const session = { sqlitePath: "sessions.sqlite", sessionId: "example" };
const report = await inspectSession(session);
console.log(report.terminal, report.configuration);
if (continueRequested && report.observation && report.open_step === null &&
    report.terminal?.kind === "completed" && !report.usage.needs_reconciliation) {
  const run = await agent.resumeSession({ ...session, observation: report.observation }, "继续");
  try {
    for await (const _ of run) { /* drain events */ }
    const end = await run.wait();
    console.log(end.type, end.type === "run_completed" ? end.stop_reason : "");
  } finally {
    await run.close();
  }
}
```

报告仅包含元数据。旧日志的 observation 可能为空，请勿将空值作为继续授权。观察过期返回 `session_stale_observation`，应重新检查。写者占用返回 `session_writer_conflict`。首次启动和恢复都可用 description 提供工具版本、授权域和策略修订，缺失时历史许可不会跨启动复用。配置比较逐项返回 `not_compared`、`unknown`、`same` 或 `changed`。详见 [读取与权限边界](quickstart.md)。

超过安全整数范围的用量或序号以十进制字符串返回，回传 observation 时原样保留。

## 5. 消费事件

从 0.3.0 起，`run_failed` 的 `kind` 为 `ContextWindowExceeded` 时，本次运行因上下文超窗终止。运行时不会自动重试同一输入或执行该响应中的工具。请缩短输入或选择更大窗口的模型后再发起运行。

`runSync` 返回 Promise（napi 侧是 async fn），resolve 出的数组里每个 event 带 `type` 字段：

```typescript
for (const event of await agent.runSync("What's the weather in Tokyo?")) {
  if (event.type !== "model_stream_chunk") continue;
  const delta = event.delta;
  if (!delta || typeof delta !== "object" || !("Text" in delta)) continue;
  const text = delta.Text;
  if (text && typeof text === "object" && "delta" in text && typeof text.delta === "string") {
    process.stdout.write(text.delta);
  }
}
```

以上代码演示从已收集的事件中提取预览。非文本增量会跳过。预览可能含已放弃的尝试，不能拼接成最终回答。需要实时显示或控制时使用[异步运行](run-controls.md)。

## 6. Event type 速查

来自 `js/types.d.ts`（与 `crates/orchest/src/events.rs` 的 `RuntimeEvent` 一一对应，由 `scripts/check-ts-event-variants.sh` 同时校验 Python 和 TypeScript 的变体）：

```
run_started                      model_call_started               model_stream_chunk
model_call_completed             model_retry                      tool_call_started
tool_call_update                 tool_call_completed              tool_call_failed
tool_call_retry                  tool_call_batch_started          tool_call_batch_item_started
tool_call_batch_item_completed   async_tool_started               async_tool_progress
async_tool_completed             skill_content_read               approval_requested
approval_granted                 approval_denied                  budget_warning
runtime_warning                  skill_missing_capabilities       skill_load_warning
context_compacted                sub_agent_started                sub_agent_completed
sub_agent_failed                 child_run_event                  sub_agent_event
hook_panicked                    agent_updated                    events_dropped
run_restarted                    run_completed                    run_failed
run_aborted
```

## 7. 类型定义

`js/` 下各文件的职责分工：

| 文件 | 角色 |
| --- | --- |
| `js/index.js` | 运行时，同时是运行时签名的唯一来源（JSDoc 注解） |
| `js/index.d.ts` | **由 `index.js` 生成**（`npm run build:types`），不要手改；CI 用 `git diff --exit-code` 卡漂移 |
| `js/types.d.ts` | 手写数据形状（`AgentOptions` / `RequestOptions` / `BudgetOptions` / `RuntimeEvent` / `StreamEvent` 等），含唯一的 `RuntimeEvent` 定义 |
| `js/native.d.ts` | napi 类与函数声明（`Agent` 定义在此） |
| `js/public.d.ts` | 包的 `types` 入口：re-export 上述三份 |

本仓库验证：`npm install` 后 `npm run typecheck`（`tsc --noEmit`，含 `js/index.js` 的 `checkJs` 与 `examples/typescript/**`）；改动 `index.js` 签名后跑 `npm run build:types` 重新生成声明。CI 里对应 `npm install` + typecheck + 生成后 `git diff --exit-code`。

## Speech synthesis

`orchest-sdk` 0.9.0 uses Rust Orchest 0.9.0 for TTS. Pass a provider,
its voice ID, and an audio format. Omit `model` to use the provider default.
MiniMax defaults to `speech-2.8-hd`. Select `speech-2.8-turbo` explicitly for Turbo.
For Volcengine, use
`providerOptions: { resource_id: "seed-tts-2.0" }` with a compatible voice.

```ts
import { startTtsDuplex, streamSynthesize, synthesize, type TtsOptions } from "orchest-sdk";

const config: TtsOptions = {
  provider: "minimax",
  voice: "English_expressive_narrator",
  format: "mp3",
};
const result = await synthesize("Hello.", config); // result.audio is a Uint8Array
const stream = await streamSynthesize("Hello again.", config);
for await (const event of stream) {
  if (event.kind === "audio") play(event.audio);
}
const usage = await stream.usage();
```

For duplex TTS, call `startTtsDuplex(config)` and consume events with
`for await` while submitting `append(text)`, `flush()`, `cancel()` or
`close()` calls. The `flush_accepted` and `flushed` events share their
`context_id` and `flush_id`. Closing drains remaining audio. Returning or
throwing from a `for await` loop releases the stream. Fatal errors reject with
`ProviderError`, including its provider error code.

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
values are `null`.

For private WSS endpoints, `providerOptions.ca_cert_pem` accepts an
additional CA certificate in PEM format. The connection still verifies TLS
and the endpoint hostname.

## 可靠输入与断线重试

在已启动的 SQLite 运行上检查 `run.capabilities().reliable_input`，宿主应在发送前保存完整请求。

```ts
import { reliableInput, type InputRequest } from "orchest-sdk";

const info = await run.reliableInput({ command: "inspect" });
if ("error" in info) throw new Error(info.error);
const { address } = info.receipt;
const request: InputRequest = { address, command: { submit: {
  id: "next-17", role: "user", mode: "follow_up", content: [{ Text: "检查下一章" }],
} } };
const saved = await run.reliableInput(request);
// 断线后使用保存的地址查询
const state = await reliableInput(session, { address, command: { query: "next-17" } });
if ("error" in state && state.error === "missing") await reliableInput(session, request);
```

工作位置过大时保留十进制字符串。更正使用 `{ correction: { work: active } }` 指向当前工作，撤回命令为 `{ withdraw: "next-17" }`。离线追加不会启动模型，前项失败或取消后用 `await agent.resumeSession(session)` 显式继续。busy 时等待写者，conflict、stale、unsupported 时停止重试。error 为 pending 或 receipt.pending 为真时保留原请求并稍后查询。

### 首次派发前持久审批

0.4.0 的声明遗漏了持久审批等待分支。以下示例使用 [0.5.0](../releases/0.5.0.md) 修正后的声明。消费完事件后，`wait()` 返回根运行的完成、失败、取消或持久审批等待。只有最后一种需要查询持久审批记录。即时审批在事件流中处理。

按[目录和权限要求](quickstart.md#工具首次调用前暂停)准备 privateDir，给 probe 注册 approval 为 always。下例假定单个等待且宿主已核实用户授权。

```ts
import { approvalSession } from "orchest-sdk";

const session = { sqlitePath, sessionId: "release" };
const durableApproval = { directory: privateDir, ttl_ms: 600000 };
const cfg = { ...session, durableApproval, description: {
  tools: { probe: "v1" }, authorization_domain: "org", policy_revision: "p1" } };
const run = await agent.startRun("publish", undefined, cfg);
try {
  for await (const event of run) { /* 消费事件 */ }
  const end = await run.wait();
  if (end.type !== "request_opened" || end.request.kind !== "durable_tool_approval")
    throw Error("no pause");
} finally { await run.close(); }

const before = await approvalSession(session);
if (!("report" in before) || before.report.approvals[0]?.stage !== "waiting")
  throw Error("no wait");
const key = before.report.approvals[0].key;
const answer = await approvalSession(session, { key, action: "approve", audit: auditId });
if ("error" in answer) throw Error(answer.error);
const fresh = await approvalSession(session);
if (!("report" in fresh)) throw Error("inspection failed");
const continued = await agent.resumeSession({ ...cfg, observation: fresh.report.observation,
  durableApproval: { ...durableApproval, key } });
```

完整保存 key，大整数保持十进制字符串。答复可在独立进程重试，同一决定幂等，也可选择 deny 或 cancel。重新检查后再用受信 agent 接管并消费、关闭 continued。busy 等待写权释放，pending 或 unconfirmed 先核实存储，unknown 交宿主核对外部结果，禁止重派。run.respond 无法放行持久等待。
