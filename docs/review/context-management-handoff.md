# Orchest 上下文管理项目交接给 Codex

2026-12-26 · 接手分支 `codex/context-management-handoff` · 在 Mac mini 的 Orchest 仓库执行

请持续负责 Orchest 上下文管理这条工作线，从当前评测推进到设计取舍、下一轮实施与验证。DeepSeek 是眼前的实验。最终要回答的是，真实多轮工作中，Orchest 怎样在不丢用户意图、证据、权限和恢复能力的前提下，提高完成率，降低上下文成本和延迟。每轮给用户简短的中文结论，说明数据支持什么、还不能证明什么、下一步是否值得做。

## 接手时先核对工作区

- 在当前仓库阅读 [AGENTS.md](../../AGENTS.md)、[工作流](../../WORKFLOW.md)、[路线图](../iteration/roadmap.md)。写 Rust 前读 [CONVENTIONS.md](../../CONVENTIONS.md)。以 Polaris、迭代契约及实际合并代码为准。本文件只记录交接。
- [PR #470](https://github.com/jianantian/orchest/pull/470) 已合并，合并点 `a2fa501ededd69f2f986ea466d7ba57df36baf2c`。本地部分文档仍写着“待评审”。先核对远端最新主线与 CI 记录，再校正文档。不要重开 #467–#469。
- 先核对 `git status --short` 和 `git branch --show-current`。本交接分支包含 #470、两轮评测代码和报告、离线证据。原设备的未提交工作区无需复制。若 Mac mini 有其他修改或任务，保留原工作区，在独立工作树检出远端交接分支。评测需要完整 Git 历史，尤其是 `4a62c260`、`93c0215d`、`3687b785`。新一轮产品开发从核实后的主线按仓库流程单独建分支和工作树。
- 在 Mac mini 上本地验证，后续不使用 Actions 做模型评测。脚本从环境或当前工作树根目录的 .env 读取 DEEPSEEK_API_KEY。Git 不同步密钥，先检查是否可用，不输出、不上传。不要外发原始私人会话。上轮临时分支 `eval/context-live-470` 和 `eval/context-deepseek-470` 只作实验记录。不要将临时 workflow 合入产品。

## 已决定的边界

**Orchest 负责 Session、Run 和一次模型请求。Task、任务验收、归属与业务授权由上层负责。** 评测可以按任务统计，SDK 不引入 Task。保留 Rust 核心，Python 和 Node 只做绑定。保持 Tool、MCP、Skill 的边界。

五类事实包括指令与用户输入、调用与结果、资源观察、约束与决定、证据与依赖。它们为同一次模型尝试提供一份可核验的快照。三项职责共用这份快照，生成一份 RequestPlan。

| 职责 | 要回答的问题 | 不可破坏的条件 |
| --- | --- | --- |
| Selection | 本次给谁看，必须带什么 | 遵守授权和版本要求，保留最新更正、仍有效的约束和依赖 |
| Representation | 用原文、短回执还是摘要 | 只替换可证明等价的结果，保留原始记录，截断不代表完整 |
| Layout | 放在哪里，前缀能否稳定 | 优先复用最早有效正文，工具组完整，Hook 后复核，重试和恢复重新检查 |

[设计与验收矩阵](../todo/state-driven-context-management.md) · [领域研究和行业对照](../research/orchest-context-management.md) · [实现前差距](../todo/context-management-iterations.md)

先看 Orchest 的约束和瓶颈，再选外部机制。Bottega 启发状态重建。Headroom 提醒我们区分可重算的纯变换与需要原件的回查。[MiniMax Code](../research/minimax-code-harness-efficiency.md) 关注前缀与成本，[MiniMax Bunny](../research/minimax-bunny-durable-execution.md) 关注执行结果、委派和恢复。跨端结果读回仍是候选方向，未随 #470 全部交付。

## 已完成的第一轮

[迭代 PRD](../iteration/context-management/prd.md) · [验证记录](../iteration/context-management/verification.md) · [接入与回退](../guide/context-management.md)

- #467 修复 Fork 继承不完整调用组，保留 Fresh 隔离。见 [Fork 回归](../../crates/orchest/tests/fork_history.rs)。
- #468 实现 [事实核验](../../crates/orchest/src/run/context/facts.rs) 和 [请求方案](../../crates/orchest/src/run/context/plan.rs)。#469 接入 [运行时](../../crates/orchest/src/run/context/runtime.rs) 及 SDK。显式开启后，可让可信同版同范围只读结果共享正文。保留 Session 历史，未开启时维持旧路径。
- [小模型合成实验](context-live-470.md) 证明特定重复负载有机会绕过摘要。用户明确认为两个小模型和合成题代表性不足。不要据此承诺生产收益或默认开启。

## 从这里继续，分三步

**一、先完成本机 DeepSeek 对照。** 直接执行 [评测报告末尾的接续步骤](context-deepseek-470.md#codex-接续)。入口为 [deepseek.py](../../scripts/context-eval/deepseek.py) 和 [Rust 测试](../../crates/orchest/tests/context_deepseek.rs)。原设备的 Work 沙盒禁网，Mac mini 需单独核实联网权限。原先的 Actions 只跑了离线步骤。离线三组首请求中，两个排障场景无变化，MiniMax 规划由 65,538 降至 61,385 个 cl100k 估算 token。尚无 DeepSeek 实测结果。评测报告中的“不推送或开 PR”仅适用于这次本地评测。

**二、用真实工作流判断下一步。** 三个恢复检查点可定位机制，不能代表完整任务成功率。下一步优先选有客观验收条件的真实多轮工作，覆盖定位问题、读写、执行测试、用户更正和恢复。测到最终验收，统计完整执行中的模型调用、摘要、失败重试、输入、缓存命中、输出及端到端延迟。对照同一模型、预算和起始状态，区分独立任务数和重复次数。保留无重复负对照。把安全错误单列，不用节省的 token 抵消。

优先核实成本落在哪些操作上。已观察到大量轮询与范围重叠，重复命令不代表结果仍然相同。分别量化可信读覆盖率、重叠片段、长结果回查、轮询变化和前缀失效。以实际数据选择值得做的方向，允许得出暂不扩展的结论。

**三、负责后续迭代闭环。** 将证据和推荐取舍写回仓库，给出少量可独立验收的交付项。按项目流程更新设计、PRD 和 issue，再推进已获授权的实现、针对性测试、工作区回归、SDK 验证、PR、CI 和 review。#470 的合并授权只适用于该 PR。后续对外操作按当时用户授权执行。每轮收尾更新路线图、验证记录和本交接入口，让下个 Codex 会话可直接接续。
