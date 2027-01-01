# Orchest 迭代路线图

> 前瞻方向、里程碑与成功指标见 [direction.md](./direction.md)。本文只记录版本状态与依赖关系。

[模型在线发现和思考等级](provider-discovery/prd.md) · #426–#428、#430、#432

[三种模型协议与官方规范对齐](protocol-conformance/prd.md) · #435–#440 · RC.4

## 当前发布

[SDK 0.11.0](../releases/0.11.0.md) 统一发布 ASR 修复与能力更新。见[发布验收](sdk-maintenance/issues/007-release-0110/spec.md)。

[SDK 0.10.0](../releases/0.10.0.md) 增加 Rust 工具完成入口。见[发布验收](sdk-maintenance/issues/006-release-0100/spec.md)。

[SDK 0.9.0](../releases/0.9.0.md) 已发布。见[正式包复验](sdk-maintenance/issues/005-registry-090/spec.md)与[反馈接入](../guide/feedback.md)。

## 迭代节奏

日常研发与正式发版分开安排。0.8.0 后以当前稳定版为接入基线，日常改进随评审合入。结合宿主反馈、实际收益和迁移成本，合并有价值的变化后再安排正式发布。严重回归或安全修复按影响单独处理。

功能迭代和重构迭代不固定交替。原则：**功能堆叠产生足够结构熵时，停下来重构降熵，然后继续**。

判断"该重构了"的信号：
- 新功能需要"绕过"已有结构才能实现
- 文件/函数超长、职责混杂、重复代码积累
- lint 违规需要 suppress 才能通过
- 测试变脆弱，改一处破多处

## 已完成

| 版本 | 类型 | 主题 |
|------|------|------|
| v0.1 | 功能 | 最小可用 Runtime（核心 loop、Tool trait、Anthropic adapter、双语言 SDK） |
| v0.2 | 功能 | MCP 集成 + 生产增强（MCP stdio/HTTP、context compaction、并行 tool call） |
| v0.3 | 功能 | 生产级完整度（sub-agent、skill 系统、code execution、budget guard） |
| hotfix 05-23 | 重构 | Runtime Contract Repair（权限 enforce、ToolMetadata enforce、SDK-skill 接通、MCP HTTP 重试安全） |
| v0.4 | 功能 | 验收 + 扩展骨架（e2e 验证、文档） |
| v0.5 | 功能 | Provider 独立 Crate（`agent-runtime-providers` 拆分、OpenAI/DeepSeek/OpenRouter adapter） |
| v0.6 | 重构 | 架构健壮性改造（run.rs 拆分、BudgetGuard 定价解耦、ApprovalBus、AgentConfig builder、MCP 并发化） |
| hotfix 05-26 | 重构 | Review 问题清偿（bug 修复、Error 治理、依赖反转、ProviderFactory、CancellationToken、CI 防线） |
| v0.6.1 | 功能 | Image AIGC Gateway（`agent-runtime-aigc-providers`、4 provider adapter、资产持久化、公共输出 contract） |
| v0.7 | 功能 | 扩展性地基 + Actor（Ractor PoC → 通过、Hook 框架、Agent-as-Tool + Handoff 两层语义、LLM Retry、Loop Detection、WorkerActor refactor、8 个使用示例） |
| v0.8 | 功能 | 持久化 + 安全 + Supervised Delegation 基础（SessionStore + SQLite、Guardrail 四层框架、ApprovalMode、Multi-subscriber Events + Watcher + InjectCmd） |
| v0.9 | 功能 | Supervised Delegation 端到端（Approval 枚举、结构化 ToolError、as_tool Builder、Steering API、LlmWatcher、supervisor 恢复、多 watcher FIFO、端到端示例） |
| v0.9.1 | 卫星 | ASR Provider Gateway（`agent-runtime-asr-providers`、Volcengine/Aliyun adapter、duplex streaming、observability） |
| v0.9.2 | 卫星 | 文档（rustdoc 清理、quickstart、Python/TS SDK 指南、basic_agent_run 示例、CI doc/example 防线） |
| hotfix 06-12 | 重构 | Code Review 问题清偿（ASR 安全、Core Runtime 正确性、Type Stub 对齐、Event Backpressure、MCP/Node 可靠性） |
| v0.9.3 | 卫星 | TTS Provider Gateway（`agent-runtime-tts-providers`、voice catalog、streaming synthesis、Volcengine/Aliyun adapter、observability） |
| v0.9.4 | 重构 | Runtime Failure Semantics（ErrorKind taxonomy、structured tool failure return、RetryHint dispatch、repeated failure hook、ActorRef restart 注释） |
| v0.9.5 | 重构 | Agent Control-Flow Hardening（ContextMode、handoff snapshot-then-swap、control-flow tests、`run_one_step` 拆分、Supervised Delegation 验证边界） |
| v0.9.6 | 卫星 | ASR Follow-up Providers（one-shot `transcribe()`、Deepgram、ElevenLabs Scribe、Soniox、AssemblyAI、Speechmatics、docs/examples） |
| v0.9.7 | 重构 | Tool Surface Extensions（Draft/Commit、deferred tool discovery、可选并行 tool execution） |
| v0.9.8 | 重构 | Runtime Safety and Observability Hygiene（code execution executor 注入、核心 observability、Python GIL 行为、静态错误 payload 清理） |
| v0.9.9 | 重构 | API Cleanup and Product Patterns（deprecated API 移除、binding shared helpers、message history CoW 评估、guardrail/team pattern examples） |
| hotfix 06-17 | 重构 | LLM Catalog 信息扩展（`Modality` / `ModelScene` / `ThinkingSpec`，`LlmModelEntry` 加 6 字段，18 条 model 数据填实，修复 DeepSeek `supports_thinking()` bug） |
| v0.9.10 | 卫星 | Minimax 多模态 Provider 接入（多模态 ContentBlock 地基、Minimax LLM/TTS/Video/Voice/Music adapter，5 个 issue 全部落地） |
| v0.9.11 | 卫星 | Omni Realtime Provider Evidence（Volcengine realtime 全双工 session、事件映射、barge-in/close/error 语义、live validation、provider-unification evidence） |
| v0.9.12 | 重构 | Provider 统一（两维重组 + registry/umbrella 墙：`orchest-protocol` 脊柱 + `orchest-provider-core` + http/stream/visual 三层 impl crate + `orchest-provider` 墙；omni + Chameleon 双标尺；realtime/asr/tts/aigc 四个模态 crate 吸收，`agent-runtime-{model,providers}` shell 移除；node/py 只经 protocol + 墙；`features=["llm"]` 无 tungstenite/OSS；8 个 issue 全部落地） |
| v0.9.13 | 重构 | `core/node/py` 改名收尾（ADR-0001 Decision 2 的延后项）：`agent-runtime-core` → `orchest`，`agent-runtime-py` → `orchest-py`，`agent-runtime-node` → `orchest-node`；Python 包 `agent_runtime` → `orchest`，npm 包 `@orchest/agent-runtime` → `@orchest/sdk`；crate 目录、workspace members、跨 crate 依赖、示例、guide 文档同步更新 |
| v0.10 | 功能 | Demo A: Briefing Desk 能力组合广度验证（本地多媒体研究简报 agent；search/read/write 工具 + approval、real ASR/TTS gateway（`FakeAsr`/`FakeTts` 从零补全）、Agent-as-Tool reviewer sub-agent、跨进程 session persist + resume；6 个 issue 全部落地；[验证报告](../review/v0_10_demo_validation.md)产出 5 项 release blocker，均已建独立追踪 issue（[#195](https://github.com/jianantian/orchest/issues/195)–[#199](https://github.com/jianantian/orchest/issues/199)），最大发现：多模态图片输入当前无公开 API 可走） |
| hotfix 2026-07-02 | 重构 | v0.10 验证报告 release blocker 清偿（[#195](https://github.com/jianantian/orchest/issues/195)–[#199](https://github.com/jianantian/orchest/issues/199) 全部关闭）：新增 `RunInput` 打通多模态图片输入公开入口、`AgentRun::resume_with_input` 支持带新问题续会话、resume 对「曾持久化但 session_store 缺失」响亮报错（`ConfigError::SessionStoreMissing`）、`SubAgentBuilder::build()` 改 `Result`、`orchest-provider` 新增可复用 `fakes::{FakeAsr, FakeTts}`（`testing` feature）；Briefing Desk demo 全量重跑（`cargo test -p briefing-desk-demo` 20/20 + 手动 `--fake` run/resume 全流程），[验证报告](../review/v0_10_demo_validation.md)与本表同步更新；live provider 验证在该 hotfix 时仍未做（无凭证环境），已由 [#258](https://github.com/jianantian/orchest/issues/258)（2026-09-22）补齐 |
| hotfix 2026-07-12 | 重构 | ADR-0002 Phase 1–2（非破坏）：六个 provider 全走 protocol factory + `ProviderProfile` 抽取、catalog 作为能力事实来源、`provider/[protocol/]model` 语法、Elss 溶解为纯 `ProviderEntry`；10 个 slice 全部落地（[#204](https://github.com/jianantian/orchest/pull/204)） |
| v0.11 | 功能 | Demo B: Research Pipeline Supervised Delegation seam evidence run（两层委派 evidence demo：supervisor 经 `AgentAsTool` 委派 worker，应用只持有 supervisor `RunHandle`，attached watcher 观察 supervisor actor 事件、primary `EventReceiver` 观察 forwarded child 事件；`ContextMode::Fresh`/`Fork`、`repeated_failure_threshold(1)` + `HookAction::Abort`、`SupervisionStrategy::Restart` 配置观察、multi-watcher FIFO / 无 drop 序列等价、terminal-event completion gate 全覆盖；70 项 provider-independent 测试（含 42 项 contract fixture）+ 5 项 provider fakes verifier 全绿，smoke 保持 credential-gated ignored；[Seam Gap Analysis](../review/v0_11_seam_gap_analysis.md) 产出 8 项 open seam blocker（[#249](https://github.com/jianantian/orchest/issues/249)–[#254](https://github.com/jianantian/orchest/issues/254)）与 1 项 open release blocker（[#255](https://github.com/jianantian/orchest/issues/255)），均已建独立追踪 issue；live provider 当时因无凭证保持 `not-run`、readiness `unverified`（[#258](https://github.com/jianantian/orchest/issues/258)）——该 gate 已由 2026-09-22 的 live 证据清偿：两个 required run `passed`，readiness `ready`，[#258](https://github.com/jianantian/orchest/issues/258) 已关闭） |
| v0.12 | 重构 | ADR-0002 Phase 3（破坏性收尾）：删除 legacy `ProviderFactory` trait 与 per-provider `*Factory`/`*Adapter` 结构，四个 Chat adapter 收敛为共享 `ChatAdapter`、两个 Messages adapter 收敛为共享 `MessagesAdapter`，provider 差异降为 `ProviderProfile` 数据（`option_support` 数据化 Strict/degrade、`capabilities`、`chat_sse_reasoning`、fallible `replay_reasoning`、canonical stop-reason 映射 + Messages 四个 hook：`messages_wire_role`/`encode_multimodal_block`/`messages_supports_adaptive`/`messages_auth_headers`）；registry 只存 `ProviderEntry`；每 provider 请求/响应逐字节保持，完整 per-provider 测试套件迁移到共享核；公开面收窄 + v1.0 迁移说明（[migration-notes](../archive/iteration/v0_12/migration-notes.md)）；3 个 slice 全部落地（[#205](https://github.com/jianantian/orchest/pull/205) → hotfix，[#206](https://github.com/jianantian/orchest/pull/206) → main） |
| hotfix 2026-07-18 | 重构 | ASR 流式方言 SegmentRef 填充：五个 WS ASR 方言的 `Transcript` 和 `EndOfSpeech` 补齐段标识，火山引擎去重重复分句。阿里云和火山引擎的标识策略后续见 [#560](../archive/hotfix/2026-12-30/issues/001-asr-segments/spec.md)；跨方言 Snapshot/Committed 同 id 契约写入 `orchest-protocol` 文档；[#210](https://github.com/jianantian/orchest/issues/210)–[#212](https://github.com/jianantian/orchest/issues/212) 关闭（[#213](https://github.com/jianantian/orchest/pull/213)） |
| hotfix 2026-07-18b | 重构 | Provider 请求正确性 + run 终止语义（music-gift 质量梳理发现）：`cache_control` 从请求顶层移到 content block 级（system 转 block 数组挂末 block，无 system 挂最后一条消息的末可缓存 block、跳过 thinking 块）；非 adaptive 模型 thinking budget ≥ max_tokens 时抬升至 budget+4096 并记 `OptionAdjustment`（修复默认配置 400）；异常 stop_reason 无 tool_use 直接 `RunFailed`（不再 push 空 User 消息循环至 max_steps）；[#214](https://github.com/jianantian/orchest/issues/214)–[#216](https://github.com/jianantian/orchest/issues/216) 关闭（[#217](https://github.com/jianantian/orchest/pull/217)） |
| v0.13 | 重构 | 生成质量地基（music-gift 质量梳理）：`AgentRun::start_with_messages` 公开多轮启动入口（Py/Node 透传 `messages`）；`RuntimeEvent::RunCompleted` 新增 `stop_reason` 区分截断完成；catalog `context_window` 经 adapter capabilities 在 `pre_start` 回填 `ModelSpec`（调用前硬校验自此生效）；`RetryClass::StreamInterrupted` + `RetryPolicy::recommended()` + 绑定 `retry=True` 一行开启重试；[#219](https://github.com/jianantian/orchest/issues/219)–[#222](https://github.com/jianantian/orchest/issues/222) 关闭（[#223](https://github.com/jianantian/orchest/pull/223)） |
| v0.14 | 重构 | Skill 机制（polaris「渐进式披露作为一等抽象」落地）：scanner 错误上报 `ScanOutcome` + `SkillLoadWarning`、frontmatter 行级解析；**零配置渐进式披露**（`<available_skills>` 元数据注入 + 内置 `load_skill` 三级加载、零 CWD 依赖）；注册容错（单 skill 失败跳过+警告、strict 开关、重名先注册者胜）；标准兼容（allowed-tools 双拼写、name/description 校验）+ env 路径注入防护；死字段裁定（声明预留不 enforce、`SkillDependencyError` 移除）；[#225](https://github.com/jianantian/orchest/issues/225)–[#229](https://github.com/jianantian/orchest/issues/229) 关闭（[#230](https://github.com/jianantian/orchest/pull/230)） |
| v0.15 | 重构 | Gen 协议与子代理语义（music-gift 质量梳理 + seam-findings Finding 2）：`MusicParams` 类型化 + provider-core `warn_unconsumed_params`（9 个 gen provider 挑拣点全接）；`GenAssetRole`（Primary/Cover/Preview）+ 类型化 `GenResult.duration_secs`（`diagnostic_metadata` 回归真诊断）；agent-as-tool 子代理失败 `Err(ToolError)`（kind/code 映射）+ 输出格式契约（`expect_output`，Fenced/Json，一次自包含纠正轮）；正确性批 C5-C7（Chat 协议多模态丢弃可见、compaction tool_use 边界对齐、工具结果回插 role 统一 `Role::User`）；`ToolContext::oneshot` + `Tool::call_oneshot`（11 处手造点清偿）；[#234](https://github.com/jianantian/orchest/issues/234)–[#239](https://github.com/jianantian/orchest/issues/239) 关闭（[#243](https://github.com/jianantian/orchest/pull/243)） |
| v0.16 | 功能 | Briefing Desk Eval Lab（应用层人工 harness 闭环：18 Loom cases、opt-in trajectory/manifest、确定性 graders、baseline/candidate compare、人工验证报告；不改 runtime/provider/bindings；[验证报告](../review/v0_16_eval_lab.md)） |
| v0.17 | 功能 | 通用 Decision 能力（System One Decisions）：`orchest-protocol` 新增独立 `Decision` 契约（Boolean/Choice/Score 类型化问答 + 请求/响应校验，公共面不含 `noul`）；provider wall 增加 `Registry::decision`/`decide`/`decision` feature；OpenRouter `/api/alpha/decisions` 为首个 adapter（默认 `~typesafe/jev-latest`，consumer id 保留 `~` 与 `/`，endpoint override 不经 chat URL normalizer，显式 key > `OPENROUTER_API_KEY` > 自定义 env）；Python/TypeScript 对称公开 `decide` 与类型声明；三语言客服分流示例 + [Decisions 指南](../guide/decisions.md)；[#295](https://github.com/jianantian/orchest/issues/295) 关闭（[#296](https://github.com/jianantian/orchest/pull/296)）；live 验证：Rust/Python/TypeScript 各一次真调用成功（[证据](../review/evidence/v0_17_live_decisions/README.md)、[PRD](../archive/iteration/v0_17/prd.md)） |
| hotfix 2026-08-05c | 重构 | Explicit Agent Name：agent 身份不再从 `system_prompt` 截取，改为 Rust/Python/Node 三端 agent 配置的必填 `name`，run hook、handoff hook 与 `AgentUpdated` 事件直接使用该字段；旧构造签名与 prompt fallback 不保留（[`b03a175`](https://github.com/jianantian/orchest/commit/b03a175)） |
| hotfix 2026-08-06 | 功能 | 原子下游 API 公开面（Murmur 下游需求）：provider-neutral `complete()`（单轮 system/user、`ResponseFormat::JsonObject`、仅 `EndTurn`/`StopSequence` 成功、可选 recommended retry，不启动 agent run）；阿里云 `qwen-audio-3.0-asr-flash` 同步 HTTP ASR（Data URL 字节直传、HTTP `sample_rate` 字符串）+ realtime 修复（context 归位 `payload.input.context`、`task-started` 启动门）；Python/TS 对称公开 `complete`/`transcribe`/`start_asr_stream`；[#285](https://github.com/jianantian/orchest/issues/285)–[#287](https://github.com/jianantian/orchest/issues/287) 关闭（[#288](https://github.com/jianantian/orchest/pull/288)） |
| hotfix 2026-08-06b | 重构 | v0.16 Eval Contract Repair：修复 corpus/grader、resolved config/attempt lifecycle、resource/result/compare gates；在最终合同上完成 14 cases / 22 attempts 的有效 live baseline（overall 100），候选因未达到 +5 gate 被拒绝，sealed scorecard 未运行；提交可复算且不含原始轨迹的[脱敏证据包](../review/evidence/v0_16_eval_repair/README.md)；[#289](https://github.com/jianantian/orchest/issues/289)–[#292](https://github.com/jianantian/orchest/issues/292) 关闭（[#294](https://github.com/jianantian/orchest/pull/294)） |
| hotfix 2026-07-27 | 重构 | v0.15 评审跟进：`new_trace_id` 混入进程级单调序列（macOS µs 时钟下同调用点 id 碰撞，flake + 生产关联断裂）；`RuntimeEvent::RunFailed` 新增结构化 `RunFailureKind`（BudgetExceeded/MaxStepsReached/Other，serde 向后兼容，agent-as-tool 分类器删除字符串匹配，Py/Node wire 声明同步）；`ToolError.external_usage` + actor 串/并行工具 Err 路径折算失败子代理 budget 回父 BudgetGuard（修复 v0.15 #236 引入的核算回退）；[#240](https://github.com/jianantian/orchest/issues/240)–[#242](https://github.com/jianantian/orchest/issues/242) 关闭（[#266](https://github.com/jianantian/orchest/pull/266)） |
| v1.0 | 功能 | 首次公开发布：8 个 crate 以 `1.0.0` 统一版本发布到 crates.io（`orchest` / `orchest-protocol` / `orchest-provider` / `orchest-storage` 受 SemVer 约束，`orchest-provider-core/http/stream/visual` 为 `=` 锁定的内部档）；[ADR-0003](../adr/0003-release-policy.md) 发布策略（MIT OR Apache-2.0、MSRV 1.87、`vX.Y.Z` tag）；publish 元数据 + license、CHANGELOG、tag 触发的 release workflow、[公开 API 冻结审查](../review/v1_0_public_api.md)（全部公开 enum `#[non_exhaustive]`、冻结 struct 清单）；`1.0.0-rc.1` 经 crates.io 冒烟验证后发布 `1.0.0`，仓库转公开；[#306](https://github.com/jianantian/orchest/issues/306)–[#311](https://github.com/jianantian/orchest/issues/311)（[#312](https://github.com/jianantian/orchest/pull/312)、[#314](https://github.com/jianantian/orchest/pull/314)–[#316](https://github.com/jianantian/orchest/pull/316)；[release v1.0.0](https://github.com/jianantian/orchest/releases/tag/v1.0.0)） |
| hotfix 2026-10-01 | 功能 | DeepSeek 模型清单与 `deepseek-flash` 图像输入：catalog 在线模型为 `deepseek/deepseek-flash`（V4.1 Flash，`[Text, Image]`）与 `deepseek/deepseek-v4-pro`（1M 上下文 / 384K 输出、高峰 CNY 价），1.0.0 的 `deepseek/deepseek-v4-flash` 行保留为 `ModelStatus::Deprecated`（身份选择仍可解析、默认发现隐藏）；思考强度映射为官方 `low`/`high`/`max`；`deepseek-flash` 的 user `Image` 编码为 Chat `image_url` part，`deepseek-v4-pro` + 图像在 `Strict` 下发请求前报 `unsupported_image_input`；无破坏性变更，随 [1.1.0](https://github.com/jianantian/orchest/releases/tag/v1.1.0) 发布（2026-10-01）；[#318](https://github.com/jianantian/orchest/issues/318)–[#319](https://github.com/jianantian/orchest/issues/319) 关闭（[#320](https://github.com/jianantian/orchest/pull/320)） |
| Session 证据 | 功能 | 2026-11-25 合入主线。Rust 可选 `session-evidence` feature 记录模型尝试、受控 adapter 输入重建、会话入账与压缩来源。Session v2 恢复契约沿用现有语义。Rust 可选功能已随 [0.2.0](https://github.com/jianantian/orchest/releases/tag/v0.2.0) 发布。[PR #362](https://github.com/jianantian/orchest/pull/362) · [PRD](../archive/iteration/session_evidence/prd.md) |
| Orchest 0.2.0 | 发布 | Python `orchest-py` 与 Node `orchest-sdk` 于 2026-11-26 发布。八个 Rust crate 于 2026-11-28 按同一 SDK 源码补发 `0.2.0`，沿用原包名。[Rust](https://github.com/jianantian/orchest/releases/tag/v0.2.0) · [Python / Node](https://github.com/jianantian/orchest/releases/tag/sdk-v0.2.0) · [归档 PRD](../archive/iteration/sdk_v0_2/prd.md) · [#330](https://github.com/jianantian/orchest/issues/330) |
| SDK 运行控制 | 功能 | 2026-11-28 合入主线。Python 和 Node 支持异步运行、按运行取消和按 ID 回复、SQLite Session v2 单写者与恢复。Node 补齐 Agent-as-Tool 和内建写文件工具。Rust CI 与三平台 SDK 安装验收通过。 [PR #368](https://github.com/jianantian/orchest/pull/368) · [归档 PRD](../archive/iteration/runtime-controls/prd.md) |
| SDK Session 证据 | 功能 | 2026-11-28 合入主线。Python 和 Node 支持按运行启用本地证据采集，并按会话分页查询模型尝试元数据。Rust CI 与三平台 SDK 安装验收通过。[PR #370](https://github.com/jianantian/orchest/pull/370) · [归档 PRD](../archive/iteration/sdk-session-evidence/prd.md) |
| 语音能力 | 功能 | ASR / TTS 能力目录与用量计量、三个方言的 Rust TTS 双工，以及 Python / Node 合成接口。Rust CI 与三平台 SDK 安装验收通过。厂商实测覆盖见归档。[PR #375](https://github.com/jianantian/orchest/pull/375) · [归档 PRD](../archive/iteration/voice-capabilities/prd.md) |
| 上下文压缩 | 功能 | 会话恢复第一阶段。持续指令可撤销和重放，普通请求和摘要分别预检，按完整工具组压缩，每步至多一次摘要。三平台 SDK 安装验证通过。[PR #398](https://github.com/jianantian/orchest/pull/398) · [PRD](../archive/iteration/context-compaction/prd.md) · [验收报告](../archive/iteration/context-compaction/verification.md) |
| 会话检查 | 功能 | 会话恢复第二阶段。Rust、Python 和 Node 可只读查看执行终态、未结算调用、用量与配置差异。接管前重新核对实例与日志位置。[PR #405](https://github.com/jianantian/orchest/pull/405) · [PRD](../archive/iteration/session-inspection/prd.md) · [验收报告](../archive/iteration/session-inspection/verification.md) |
| 可靠输入 | 功能 | 会话恢复第三阶段。Rust、Python 和 Node 支持按实例和提交 ID 判重、查询及撤回。更正在工具组闭合后纳入，后续输入按持久终态逐项推进。[PR #414](https://github.com/jianantian/orchest/pull/414) · [PRD](../archive/iteration/reliable-input/prd.md) · [验收报告](../archive/iteration/reliable-input/verification.md) |
| 持久审批 | 功能 | 会话恢复第四阶段。显式启用后可跨进程检查、答复和继续首次工具审批。派发标记已落盘但结果缺失时，交由宿主核对，禁止自动重派。[PR #423](https://github.com/jianantian/orchest/pull/423) · [PRD](../archive/iteration/durable-approval/prd.md) · [验收报告](../archive/iteration/durable-approval/verification.md) · [四阶段复查](../review/session-recovery.md) |
| 会话恢复端到端回归 | 测试 | 同一 SQLite 实例串联两次压缩、只读检查、可靠更正和持久审批。SDK CI 已覆盖 Rust 发起、Python 答复和 Node 接管。[PR #425](https://github.com/jianantian/orchest/pull/425) · [验收与复现](../archive/iteration/session-recovery-e2e/prd.md) |
| Qwen4 Chat 接入 | 功能 | Aliyun Qwen4 Chat provider：`aliyun/qwen4-max`、`aliyun/qwen4-35b-a3b` 经 provider wall 身份选择可调用（`enable_thinking`/`thinking_budget` 方言、`reasoning_content` SSE、1M 上下文目录、CNY 定价）；两模型 live 思考流式 + 工具两轮回填验证通过。[PRD](./qwen4-chat/prd.md) · [#462](https://github.com/jianantian/orchest/issues/462) |
| 阿里云语音输入与流式分句 | 功能与修复 | Qwen Audio 3.1 Message 与同步 Flash 可按模型选择。阿里云和火山引擎同句标识保持稳定。阿里云 ASR 透传厂商参数及错误详情。[PR #563](https://github.com/jianantian/orchest/pull/563) · [PRD](../archive/iteration/aliyun-asr/prd.md) · [联调记录](../archive/iteration/aliyun-asr/issues/002-options/spec.md) |
| 流式 ASR 可靠性 | 功能与修复 | 六条流式识别路径支持超时、取消与可选耗时诊断。阿里云与火山引擎 openspeech 提供分段时间，阿里云清理未提交草稿。[PR #570](https://github.com/jianantian/orchest/pull/570) · [验收记录](../archive/iteration/asr-reliability/prd.md) · [使用指南](../guide/asr-reliability.md) |
| 显式部署推理与执行控制 | 功能与验证 | Rust 显式绑定可按部署声明 Messages 与 Responses 推理档位。三端重试及运行取消已复验，保留执行控制 API。[PR #571](https://github.com/jianantian/orchest/pull/571) · [验收记录](../archive/iteration/explicit-reasoning/prd.md) · [使用指南](../guide/model-protocols.md) |

## 迭代编号约定

- **主线迭代**（v0.7、v0.8、v0.9）：runtime 核心能力演进，有依赖链
- **卫星迭代**（v0.6.1、v0.8.1 ...）：与主线并行或从已完成主线切出的独立模块（易用性工具、扩展 crate 等）。独立 crate，不阻塞主线，按就绪时间合入
- 新迭代可用主题命名，独立跟踪任务与验收。公开包版本和实际交付范围记录在[发布计划](../releases/0.3.0.md)。

## 规划中

### [SDK 自动反馈与持续改进](sdk-feedback/prd.md)

稳定维护阶段优先从运行和验收事实中获取反馈。[本地自动汇总](sdk-feedback/issues/001-automatic-feedback/results.md)已在独立消费者和固定宿主副本完成验证。[galac 同机回流](sdk-feedback/issues/002-galac-feedback/results.md)已完成隔离验证。[自托管项目对话](sdk-feedback/issues/003-live-receipts/results.md)已完成限时受控采集。

按 [F3–F4 计划](sdk-feedback/feedback-loop.md)，0.9.0 基线已有 [F3.0 汇总契约](sdk-feedback/issues/006-window-contract/spec.md)和 [F3.1 同机接收联验](sdk-feedback/issues/007-local-relay/results.md)。galac 使用隔离服务与合成请求。[Motif 创作回流](sdk-feedback/issues/011-motif-feedback/results.md)已验证两个入口的改稿、重试、费用覆盖和终态入队。[Murmur 同机回流](sdk-feedback/issues/010-murmur-feedback/results.md)已用正式 0.10.0、隔离服务和合成请求验证采样与日报。[F3.2 日报与版本对照](sdk-feedback/issues/008-coverage-daily/results.md)已完成固定时钟回放。[F3.3 首轮复盘](sdk-feedback/issues/009-tool-completion/results.md)从 #551 复现了交付后的额外推理失败。Rust 候选允许宿主工具显式请求结束。下一步按授权核对实际采用、交付质量和累计成本。尚无持续生产样本，此项不触发 SDK 发版。

### [SDK 成熟度迭代](sdk-maturity/prd.md)

P0 至 P3 [首轮工程验收](sdk-maturity/prd.md)已合入 [#515](https://github.com/jianantian/orchest/pull/515)，进入[稳定维护与使用反馈](sdk-maintenance/prd.md)。稳定基线为 0.9.0。[自部署网关对照](sdk-maintenance/issues/001-explicit-binding/results.md)覆盖 0.6.0 和 0.8.0。Orchest 独立维护单次调用、流式任务和持久恢复三类[可运行场景](../../examples/sdk-maturity/README.md)。保留[三端指南修正](sdk-maturity/issues/006-public-journeys/results.md)和[补读内存优化](sdk-maturity/issues/008-readback-cost/results.md)。[前台操作](sdk-maturity/issues/009-foreground-controls/results.md)、[跨进程交接](sdk-maturity/issues/010-evidence-handoff/results.md)及[跨协议工具任务](sdk-maturity/issues/011-provider-journey/results.md)支持沿用现有公开接口。下一轮依据[整体验收表](sdk-maturity/prd.md#3-整体验收表)中的实际接入、生产等待与交付成本决定投入。

[产品接入审查](sdk-productization/maturity-review.md)与[交付验证](sdk-maturity/issues/003-delivery/results.md)是历史依据。产品自行升级。仅针对明确的兼容问题或共同需求，才使用固定版本联调。

### SDK 产品化历程与稳定基线

[SDK 产品化路线图与实施清单](sdk-productization/prd.md)已完成 [#472 持久审批等待类型](sdk-productization/issues/001-approval-wait/spec.md)与 [#473 三端候选制品和 galac 本机验收](sdk-productization/candidate.md)。[#474 Rust 运行控制与 #475 发布预演](sdk-productization/controls.md)本机验收通过。[0.5.0](../releases/0.5.0.md) 已[完成正式包复验](sdk-productization/issues/006-registry/spec.md)。P1.1 [#477 宿主存储一致性](sdk-productization/issues/005-store/spec.md)通过工作区与正式制品验证。P1.2 权限与诊断已通过 [0.6.0 正式制品验收](sdk-productization/issues/010-registry-060/spec.md)。

新 SDK 接口先验收用户的正常调用、失败恢复和资源清理路径，再验收架构边界与性能。两端先用公开 API 写出最小示例，Rust 负责共享语义，绑定负责语言习惯、类型映射与资源接线。性能验收记录固定负载、运行环境和基线波动，优先优化测得的主要开销。已有调用路径超出基线波动的回退须在迭代验收前解释并处理。

Rust、Python 和 Node 当前稳定版为 [0.9.0](../releases/0.9.0.md)。见[发布前验收](sdk-maintenance/issues/004-release-090/results.md)与[正式包复验](sdk-maintenance/issues/005-registry-090/spec.md)。

### SDK 0.8.0 共享轨迹与结果补读

[0.8.0](../releases/0.8.0.md)包含三端已提交结果补读、SQLite 兼容调整与 Rust 可选 ATIF 轨迹。[发布前验收](sdk-productization/issues/024-release-080/spec.md)覆盖旧会话恢复与三个产品的归档接入。

galac、Motif、Murmur 都需要长期积累可交换的运行记录。由此将 P3 的单段参考转换提升为 [Rust SDK 的可选能力](../guide/trajectories.md)。[三个入口的隔离验证](sdk-productization/issues/023-shared-trajectories/verification.md)覆盖已确认会话、临时运行和单次调用。产品继续持有授权、索引、版本与验收。下方 P3 记录描述各阶段当时的交付范围。

### SDK 执行证据与轨迹 P3

[P3.0 领域设计](sdk-productization/execution-evidence.md)明确原生执行、宿主任务与 ATIF v2 交换视图的边界。[三端正式包实验](sdk-productization/issues/017-execution-evidence/verification.md)复现一次运行中两份已提交回答与一个根结果的差异。[P3.1 已提交结果补读](sdk-productization/issues/018-committed-results/spec.md)复用存储提供的身份与确认位置，验证[三端只读接入](../guide/committed-results.md)和宿主成本。

[SQLite 兼容性](sdk-productization/issues/019-sqlite-compat/spec.md)验证内置存储与 galac 的 SQLx 共存及旧库恢复。[P3.2 ATIF v2 参考适配](sdk-productization/issues/020-atif/verification.md)用授权来源复核每段交互、动作和终态。[独立示例](../../examples/atif/README.md)按需离线运行。

[P3.3 尝试与费用归属](sdk-productization/issues/021-attribution/verification.md)验证同一候选调用可有多个尝试，只有原始准入拥有调用归属。沿用现有 SDK 与[诊断指南](../guide/host-diagnostics.md)。

**[P3 阶段收口](sdk-productization/issues/022-closeout/spec.md)**后，三端补读与 SQLite 兼容调整已随 0.8.0 发布。最初的 ATIF v2 示例现用于独立核对 SDK 输出。P3.4 已复验隔离接手条件，真实跨 Runtime 交付对照留待业务任务触发。

### SDK 运行完成语义 P2

[P2.0 宿主基线](sdk-productization/issues/011-host-completion/spec.md)对照普通任务、Avatar 流式对话和委托决策。[P2.1 已合入主线](sdk-productization/issues/012-result/spec.md)在正常结束时校验结构化对象，宿主保留业务接纳与提交权。见[接入指南](../guide/run-completion.md)。[P2.2 预览参考实现](sdk-productization/issues/013-message-preview/spec.md)通过同一事件流对照两个宿主。

[P2.3 请求核对](sdk-productization/issues/014-attempt-identity/spec.md)让 Rust 宿主在准入前关联模型尝试，费用与外部效果由宿主核对。见[诊断指南](../guide/host-diagnostics.md)。

### SDK 宿主接入 P1.2

[最小 Skill 授权](../guide/skill-permissions.md)与[宿主诊断示例](../guide/host-diagnostics.md)已可使用正式包。迁移权限配置前，先确认所有运行端均支持新策略。

### 上下文管理（#467–#469）

[一个迭代，三项交付](context-management/prd.md)。已接入 Rust、Python 和 Node，使用方式见[上下文管理指南](../guide/context-management.md)。跨轮增量和缓存定价待实测后决定。

### v1.2 — 语音契约补齐与新 provider（历史发行，Git 标签 `v1.2.0`）

两件增量的事，都赶在 SDK 0.2 之前：按 [ADR-0006](../adr/0006-voice-session-model.md) 补语音契约（`SessionInput::Finalize`、各方言补 Turn 与原生 finalize、方言无关的契约测试）并重设计 Python / Node 的 ASR 流式接口（语音线 V1）；接入 Vercel AI Gateway 的 chat 与 decision、Fireworks 的 chat（Fireworks decision 延后，owner 2026-10-27）。权威范围见 [`v1_2/prd.md`](./v1_2/prd.md)（[#342](https://github.com/jianantian/orchest/issues/342)–[#348](https://github.com/jianantian/orchest/issues/348)）。

**不在范围内**：语音 V2–V5；Vercel / Fireworks 的语音、图像、embedding。

### v2.0 — Runtime 契约与可靠性（历史契约发行，Git 标签 `v2.0.0`）

把 Orchest 从"能跑 agent 的 runtime"变成"宿主可依赖的 runtime"：执行态以 append-only 事件日志为唯一真相，checkpoint 每 step 落盘（工具副作用派发前额外落标记），崩溃后用合成闭包事件交代进行中的副作用而不自动重跑；权限原语升到工具级 + 命令模式级 + 路径级并支持批准作用域与沙箱注入点；取消可抢占模型流、工具与审批等待；canonical 事件零丢失；提供能力探测面。

这是 [方向与里程碑](./direction.md) 的 **M1**，决策依据 [ADR-0005](../adr/0005-host-integration-contract.md)。该契约最初通过 Git 标签 `v2.0.0` 发布。当前 crates.io 的 Rust `0.2.0` 沿用该契约。

8 个 issue：会话事件日志 → checkpoint 与恢复 → in-flight 副作用账本 → 阻塞请求通道 → 原生权限模式表面 → 取消语义 → 事件模型与能力探测 → canonical 事件零丢失。权威范围与验收标准见 [`v2_0/prd.md`](./v2_0/prd.md)。

9 个 issue 的第 9 个让 Python / Node 绑定跟上新契约并透传 `abort` 与按 request id 的回复。完整控制面已在[运行控制迭代](../archive/iteration/runtime-controls/prd.md)交付。

**不在范围内**：产品语义（计划提案、任务计划、Task/Thread/Workspace）；宿主权限档映射与 UI；OS 级沙箱实现（M4）；持久委派与后台子 agent（M3）；SDK 控制面的完整重设计（运行控制迭代）。

### 全双工语音补齐（后续规划）

语音线的 V5：omni 输出侧生命周期、`Interrupt` 带已播放位置、轮次检测便携选项、第二个全双工 provider；SDK 暴露 `RealtimeSession`。与 M2（galac 适配，在 `multivac` 仓库）同期。

### 语音迭代线（卫星，规划）

按 [ADR-0006](../adr/0006-voice-session-model.md) 的六个概念（Session / Stable / Draft / Turn / Finalize / Extras）统一语音接口，各厂商协议与聚合服务映射进来。五步：V1 契约补齐（`SessionInput::Finalize`、Turn 补齐、契约测试、SDK ASR 流式接口重设计）→ V2 能力目录与音频计量 → V3 聚合与网关 provider → V4 TTS 双工 → V5 全双工生命周期与第二个 provider。V1 已随 v1.2 和 SDK 0.2 交付。V2 和 V4 已完成迭代验收，V5 随 galac M2 同期推进，V3 尚未排期。范围与验收见 [`voice/plan.md`](./voice/plan.md)。

**不在范围内**：中转站功能（鉴权、预算、请求日志）；端侧 VAD；附和词过滤与管线编排。

### 固定 SDK 版本升级模型（规划）

在已支持的路由上通过配置切换模型。先验证语音路由和 Chat 未知模型行为，再覆盖生成任务。三语言分别固定制品验收。在线发现独立交付。[PRD](./model-routing/prd.md) · [详细设计](./model-routing/design.md) · [实施计划](./model-routing/plan.md)

### 依赖图

```
✅ v0.7: Hook + Handoff + Actor
            │
            ▼
✅ v0.8: Session + Guardrail
        + SD 基础通信层
            │
            ▼
✅ v0.9.2: 文档
            │
            ▼
✅ v0.9.4: Failure Semantics
            │
            ▼
✅ v0.9.5: Control-Flow Hardening
            │
            ▼
✅ v0.9.6: ASR Follow-up Providers
            │
            ▼
✅ v0.9.7: Tool Surface Extensions
            │
            ▼
✅ v0.9.8: Runtime Safety + Observability
            │
            ▼
✅ v0.9.9: API Cleanup + Product Patterns
            │
            ▼
✅ v0.10: Demo A — 能力组合广度验证（Briefing Desk）
            │
            ▼
✅ v0.11: Demo B — Supervised Delegation 深度验证（Research Pipeline）
            │
            ▼
✅ v0.12: ADR-0002 Phase 3 — legacy adapter/factory 移除（重构，v1.0 冻结前）
            │
            ▼
✅ v1.0: 首次公开发布（历史标签 v1.0.0，2026-10-01）
            │
            ▼
✅ v1.2: 语音契约补齐（语音线 V1）+ Vercel AI Gateway / Fireworks（历史标签 v1.2.0，2026-11-10）
            │
            ▼
✅ v2.0: Runtime 契约与可靠性（会话事件日志 + checkpoint + 副作用账本 +
        权限表面 + 取消 + 零丢失事件 + 能力探测 + 绑定跟上；破坏性，Rust 2.0.0）
        （历史标签 v2.0.0，2026-11-10）
        │
        ├─► ✅ Orchest 0.2.0: Rust / Python / Node 已发布
        ├─► ✅ SDK 运行控制 ── 本地会话恢复 ──► ✅ SDK Session 证据
        ├─► ✅ 上下文压缩 ──► ✅ 会话检查 ──► ✅ 可靠输入 ──► ✅ 持久审批
        ├─► 语音 V2 + V4（依赖语音 V1）
        ├─► 后续：全双工补齐（语音线 V5）
        ├─► ✅ Session 证据（Rust 0.2.0 已发布）
        ├─► M2: galac 本地 Task Runtime 接入评估
        └─► M3: 生态地基（provider 目录、包格式、委派层）

✅ v0.10: Briefing Desk
            │
            ▼
   v0.16: Briefing Desk Eval Lab
   （应用层、人工驱动、非阻塞；不进入 v1.0 依赖链）

✅ v0.9.1: ASR Provider Gateway（卫星，已完成）
✅ v0.9.3: TTS Provider Gateway（卫星，已完成）
✅ v0.9.10: Minimax 多模态 Provider 接入（卫星，已完成）
            │
            ├──────▶ v0.10 Demo A 消费（ASR/TTS/多模态图像 → 模态广度验证）
            ▼
✅ v0.9.11: Omni Realtime Provider Evidence
            │
            ▼
✅ v0.9.12: Provider 统一（重构，已完成）
        （orchest-protocol 脊柱 + http/stream/visual 三层 + orchest-provider 墙；
         omni + Chameleon 双标尺；四个模态 crate 吸收 → docs/archive/iteration/v0_9_12/）
            │
            ▼
✅ v0.9.13: core/node/py 改名收尾（重构，已完成）
        （agent-runtime-{core,py,node} → orchest-{runtime,py,node}；
         python 包 agent_runtime → orchest；npm 包 → @orchest/sdk；ADR-0001 revisit 项关闭）
```

## 能力缺口全景

下表汇总研究文档（[vs OpenAI/Claude SDK](../research/sdk-comparison/orchest-vs-openai-claude-sdk.md)、[vs DeerFlow/Craft](../research/sdk-comparison/orchest-vs-craft-deerflow-gap-analysis.md)、[vs pi-agent](../research/sdk-comparison/orchest-vs-pi-agent-gap-analysis.md)、[Actor Model 评估](../research/sub-agent/actor-model-evaluation.md)、[Sub-agent Handoff vs Agent-as-Tool](../research/sub-agent/sub-agent-handoff-vs-agent-as-tool.md)）识别的缺口与规划版本的映射：

| 能力 | 当前状态 | 规划版本 |
|------|---------|---------|
| Python / Node SDK 安装 | 从 PyPI 和 npm 安装三个支持平台的预构建包 | ✅ SDK 0.2 |
| Python / Node SDK 运行控制与本地恢复 | 异步消费事件，按运行取消和回复，按 Session ID 恢复和追加输入 | ✅ [SDK 运行控制](../archive/iteration/runtime-controls/prd.md) |
| Actor Model（Ractor）PoC | ~~proto-actor~~ → WorkerActor (Ractor) | ✅ v0.7 |
| Hook / 中间件框架 | ~~零扩展点~~ → Hook trait（9 hook 点） | ✅ v0.7 |
| Sub-agent 语义统一（Agent-as-Tool + Handoff） | ~~双路径并行~~ → Agent-as-Tool + Handoff 统一 | ✅ v0.7 |
| LLM Retry / 容错 | ~~失败直接 return~~ → RetryPolicy（指数退避） | ✅ v0.7 |
| Loop Detection | ~~无~~ → LoopDetectionHook（warn + abort） | ✅ v0.7 |
| 上下文窗口保护 | 已知窗口时校验消息、工具和输出预留。可选压缩保护持续指令、待处理更正和工具配对。 | ✅ [第一阶段](../archive/iteration/context-compaction/prd.md)和[第二阶段](../archive/iteration/session-inspection/prd.md)已合入主线 |
| 上下文选择、表示与布局 | 按次组装请求，保护完整调用组，复用可核验的同版正文 | [上下文管理](context-management/prd.md) · 已发布，按需启用 |
| 会话恢复前检查 | 无需启动 worker 即可检查日志。支持条件接管的后端在写锁内核验观察位置 | ✅ [会话检查](../archive/iteration/session-inspection/prd.md) |
| 可靠用户输入 | 文件 SQLite 支持持久回执、断线重试和按工作纳入。内存后端不支持可靠模式 | ✅ [可靠输入](../archive/iteration/reliable-input/prd.md) |
| 首次工具审批 | 文件 SQLite 支持离线决定和条件接管。已派发工具、工具内提问和重试审批不适用首次审批恢复 | ✅ [持久审批](../archive/iteration/durable-approval/prd.md) |
| Session 持久化 | ~~无~~ → SessionStore trait + InMemory + SQLite | ✅ v0.8 |
| 模型调用证据 | Rust 宿主可启用本地采集、查询和重建已授权的 adapter 输入。Python / Node 已接入按运行启用与分页查询尝试元数据。 | ✅ Rust 0.2.0 已发布。[SDK Session 证据](../archive/iteration/sdk-session-evidence/prd.md)已合入主线。 |
| Guardrails | ~~无~~ → 四层 Guardrail 框架（Input/Output/ToolInput/ToolOutput） | ✅ v0.8 |
| 权限模型扩展 | ~~`requires_approval: bool`~~ → run 级 ApprovalMode 策略 | ✅ v0.8 |
| 双向通信 + 多方事件订阅 | ~~RunHandle 只有 wait + approval~~ → Multi-subscriber + Watcher + InjectCmd | ✅ v0.8 |
| Supervised Delegation 基础 | ~~无~~ → Watcher trait + InjectCmd 双向通信 | ✅ v0.8 |
| Mid-run Steering | ~~只有 approval~~ → Steering API | ✅ v0.9 |
| Supervised Delegation 完整 | ~~无~~ → LlmWatcher + supervisor 恢复 + 多 watcher FIFO | ✅ v0.9 |
| galac M2 Supervised Delegation seam readiness | v0.11 deterministic evidence 已通过；[Seam Gap Analysis](../review/v0_11_seam_gap_analysis.md) 中 SB-1–SB-8、RB-1 与 P1-6 均已 `verified`；required live provider 两项均 `passed`（normal + controlled-fault，4/4 复现），readiness `ready` | #258 证据已复核关闭（#301–#305 收尾 backlog） |
| Image AIGC Gateway | ~~无~~ → **v0.6.1 已完成** | ✅ |
| ASR Provider Gateway | v0.9.1 接入。支持 Qwen Audio 3.1 实时、语音消息和同步识别，提供能力查询与原始错误详情。[接入指南](../guide/aliyun-asr.md) | ✅ |
| TTS Provider Gateway | ~~无统一 TTS provider crate~~ → **v0.9.3 已完成** | ✅ |
| 多模态图片输入（`ContentBlock::Image` 经 agent loop） | ~~v0.10 demo 验证发现无公开 API 可走~~ → **hotfix 2026-07-02 已完成**：新增 `RunInput` 类型，`AgentRun::start(config, RunInput, ..)`；`RunInput::text(..)`/`.with_image(..)`/`.from_blocks(..)` 覆盖纯文本与多模态；demo `describe_image` 工具驱动真实 `ContentBlock::Image` → `ModelAdapter::complete()` 调用（[#195](https://github.com/jianantian/orchest/issues/195)） | ✅ |
| Harness eval / trajectory 闭环 | ~~无应用层闭环~~ → **v0.16 + hotfix 2026-08-06b 已完成**（Briefing Desk Eval Lab：corpus/recorder/graders/runner/compare；有效 live baseline、保守 attempt/resource contract、可复算[脱敏证据](../review/evidence/v0_16_eval_repair/README.md)；仍为 demo-local，非 core） | ✅ |
| 通用 Decision 原子判断（Boolean/Choice/Score） | ~~无独立能力，窄判断只能借 ChatModel 或直连 provider~~ → **v0.17 已完成**：protocol `Decision` 契约 + registry 能力桶 + Rust/Python/TS `decide`；OpenRouter Decisions 为首个 provider，HTTP-free 的本地实现可注册替换 | ✅ |
