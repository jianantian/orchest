# 固定 SDK 版本升级模型

应用在已有路由上切换模型时只改配置。保持现有公开入口、默认模型和离线查询行为。路由选择、接入成本和错误示例见[PRD](./prd.md) · [详细设计](./design.md)。

尚未确定发布版本。当前覆盖和局限见[验收记录](issues/007-artifact-verification/verification.md)。001 至 007 已合入。008 单独交付，见 [Rust 调用示例](../../../crates/orchest-provider/README.md#list-models-for-one-account)。实施前按[仓库工作流](../../../WORKFLOW.md)建立 GitHub issues。001 至 006 和 008 涉及公开行为，合入前须评审调用示例及兼容性。

```text
main → 001 → 003 → 004 ┐
           ↘ 005 → 006 ├→ 007
main → 002 ────────────┘
001 + 002 → 008
```

## 验收方法

每个 PR 先在主线保存基线，再在相同机器、构建选项、并发和本地服务下跑候选。构造测试分开测首次初始化和复用后的选择，使用同一 provider 的已知模型。未知模型原先被拒绝时只报告新路径的绝对值。新增绑定与等价 Rust 调用比较，单列跨语言开销。

- 冷启动使用新进程，热路径先预热。各组交替采样至少 30 次，记录样本、p50 和 p95。构造微基准按批计时后折算单次，避免计时器影响。
- 暂定当 p95 同时回退超过 10% 和 0.1 ms 时暂停合入并复测定位。纯选择另测目录扩展前后，模型条目增加十倍时热选择 p95 回退超过 10% 须排查线性扫描。阈值是评审建议，尚无实测结论。
- 本地服务记录实际请求次数。模型切换新增列表请求、每帧重新选路或重试重复提交均为失败。用固定输入比较首个有效事件，排除公网波动。
- 每项运行 workspace test、Clippy、fmt 和仓库 lint。公开入口联调用本地 HTTP 或 WebSocket 服务，生产要求 TLS 的路径使用测试证书。真实上游另列授权范围、请求结果与未验证项。

## 001 验证一条完整的 Rust 路由

[规格](./issues/001-typed-construction/spec.md) · [步骤](./issues/001-typed-construction/plan.md)

- [x] 从 main 开始。复用现有 Registry 接口，修改 `orchest-provider/src` 及 stream tier 的 ASR 注册。先接阿里云流式 ASR。
- [x] 复用同一构造函数生成原有目录工厂和显式入口。测试默认、已知、未知、空 ID、未编译、错误操作、模拟第二路由和自定义 Registry 隔离。验证无默认 feature 和仅 llm 的构建。
- [x] 从 Rust 公开入口输入两个目录外 ID。抓取 run-task 帧并收到转写。增加同路由模型记录时构造函数和绑定均无改动。
- [x] 对比已知模型选择、冷构造、热构造和扩大目录后的热选择，执行通用门槛。

## 002 修正 Chat 对未知模型的推断

[规格](./issues/002-chat-facts/spec.md) · [步骤](./issues/002-chat-facts/plan.md)

- [x] 从 main 独立开始。修改 HTTP tier 的 catalog、chat、messages、providers 和 pricing。覆盖 `orchest/src/run` 和 budget 的行为测试。
- [x] 保留公开查询和旧协议解析。内部按完整路由和部署取模型事实。测试同名直连与网关、含斜杠 ID、显式协议、自定义 URL、用户指定的上下文、已知价格和未知价格。
- [x] 通过真实 runtime 和本地 Chat 服务发送目录外模型。请求超过原猜测窗口仍能到达。用户显式上限仍拦截。用量保留，未知价格无估算。验证预算跳过未知费用并在指南说明影响。
- [x] 对比构造、请求编码和首个文本事件。关闭列表服务后仍能调用。

## 003 接通批量与流式 ASR

[规格](./issues/003-asr/spec.md) · [步骤](./issues/003-asr/plan.md)

- [x] 依赖 001。复用 `orchest/src/bindings/asr.rs` 的默认选择，修改 HTTP 和 stream tier 的 ASR adapter、注册及两端 asr 和 asr_stream 模块。默认选择和显式路由解析由 Rust 负责。
- [x] 为每条 ASR 路由记录实际上游选择字段、可覆盖条件、能力和计量依据。测试同名冲突、批量流式误用、旧默认值及 finalize 能力。保留已发布的选择器兼容行为。
- [x] 从三语言公开入口验证阿里云批量与流式请求。用火山 fixture 核对资源头、固定字段、事件和计量。不能表达的模型在连接前失败。
- [x] 比较构造、首个转写延迟及持续发送时的路由解析次数。

## 004 接通 TTS 和 Rust Realtime

[规格](./issues/004-tts-realtime/spec.md) · [步骤](./issues/004-tts-realtime/plan.md)

- [x] 依赖 003。通过两端已有的共享 TTS 入口修改 `orchest-provider/src/tts.rs`、相关语音 tier 和 omni。Realtime 新绑定归[语音 V5](../voice/plan.md)。
- [x] 覆盖一次、音频流、双工和全双工的操作差异。测试 model、voice、speaker、resource 与必需能力。未知值不能自动继承其他模型的 words、flush 或价格。
- [x] 从公开 API 启动 A，切到 B，再结束 A。核对握手、启动帧、音频、事件与各自的计量。
- [x] 对比首个音频事件延迟和持续流的路由解析次数。

## 005 Rust 图片、视频和音乐

[规格](./issues/005-gen-task/spec.md) · [步骤](./issues/005-gen-task/plan.md)

- [x] 依赖 001。修改 `orchest-provider/src`、HTTP 和 visual tier 的生成注册及 `orchest-provider/tests/selection.rs`。按输出类型限制候选，测试同类歧义和错误资产类型。
- [x] 用公开入口调用火山图片、视频和 MiniMax 音乐 fixture。断言 ID、端点、资产角色和媒体类型。同步结果沿用原实例。视频在配置切换后从旧部署继续查询，并用保存的部署引用重建实例验证可恢复路径。
- [x] 比较构造和首次提交延迟。每个任务仅提交一次，恢复只查原任务。

## 006 Python 和 Node 生成 API

[规格](./issues/006-generation-bindings/spec.md) · [步骤](./issues/006-generation-bindings/plan.md)

- [x] 依赖 005。两端 Cargo 清单启用 gen。修改绑定、类型声明、包导出、python/tests、js/tests 和 SDK changelog。Rust 统一持有 adapter 并执行 submit、poll、fetch。
- [x] 测试成功、失败、超时、取消等待与错误映射。首期仅承诺进程内完成。文档说明调用方无法用此入口恢复未取回任务。
- [x] 安装 wheel 和 npm 平台包访问 005 的三个服务。比对结果和请求序列。取消等待不能报告为上游已取消。
- [x] 比较 Rust 和绑定的首次提交延迟。对比主线制品体积、导入耗时与依赖变化，单列 visual 引入的成本。

## 007 固定制品验收

[规格](./issues/007-artifact-verification/spec.md) · [步骤](./issues/007-artifact-verification/plan.md)

- [x] 依赖 002、004 和 006。将回归用例接入[制品验证手册](../../../.agents/skills/verify-orchest/SKILL.md)，保留源码提交、制品哈希和可重放命令。
- [x] 在 Linux x64、Linux arm64、macOS arm64 上分别固定 Rust 二进制、Python wheel 和 npm 包。按实际公开入口验证 Chat、语音和生成。区分可传 ID、依赖资源和固定协议的路由。
- [x] 同一进程执行 A、B、回滚 A。可传 ID 的路由使用两个目录外模型，保留 A 会话和视频任务。断言请求、事件、用量、结果和制品哈希。列表服务关闭期间全部用例仍通过。
- [x] 汇总各 PR 的主线对照和本地请求计数。缺少实际请求证据的 provider 不列为已验证。

- [x] 在隔离的测试构建里，同一 provider 的两个图片服务从三端调用。省略服务要返回一致、有序的候选列表。空白、未知及操作不匹配时不得发请求。显式选择任一服务只能请求该服务一次。不得将测试服务加入发布构建。
- [x] 对固定制品矩阵以外的内置供应商，使用本地 HTTP 或 WSS 服务核对实际选择字段和结果；固定协议需验证不支持的选择在连接前被拒绝。

## 008 可选的在线发现

[规格](./issues/008-optional-discovery/spec.md) · [步骤](./issues/008-optional-discovery/plan.md)

- [x] 依赖 001 和 002，独立发布。修改 `orchest-provider` 和对应 tier。显式异步调用返回拥有型记录，标明范围和来源。保持静态 Registry 与正常调用独立。
- [x] 测试分页、空页、缺字段、鉴权失败、账号隔离、字段冲突和未知值。列表成功不能直接证明路由调用资格。
- [x] 用本地 OpenAI 和 Anthropic 列表服务验证基础与结构化数据。停服后重跑目录外调用，断言零列表请求。
- [x] 按页记录发现延迟与请求数。相同页数不多发请求，正常调用仍满足通用门槛。
