# Orchest 与 Pi 1.8 的会话及持久执行差距

2026-12-18 复查 · Orchest [main@c20e32af](https://github.com/jianantian/orchest/tree/c20e32afa0fce1b55c0a17c9fdf5f90e1a5e5c3a) · Pi [v1.8.0](https://github.com/earendil-works/pi/tree/v1.8.0/packages)（867444aa）。沿用 12 月 16 日的 Pi 基线，便于判断四阶段带来的变化。本文仅提出研究建议，不改变[运行时契约](../../iteration/v2_0/prd.md)、[路线图](../../iteration/roadmap.md)或 [0.3.0 发布范围](../../releases/0.3.0.md)。

## 结论

上次优先建议的四项能力都已落地。宿主可以在进程退出后查明审批、接收更正、批准并接管原工作，第二次压缩后仍能查到提交和审批的结算记录。**下一步最值得做的是让接管者用一次只读检查看清剩余工作、阻塞原因，以及哪些操作必须先核对外部状态。** 目前这些答案分散在会话检查、单笔输入收据、审批报告和工具结果中。

- 从 **AgentSession** 借鉴对“下一轮模型会看到什么”的解释能力，特别是输入纳入边界、压缩来源和用量有效期。先提供只读数据，交互界面和模型选择留给宿主。
- 从 **Durable Harness** 借鉴工作状态、阻塞原因、唤醒条件和跨进程重启上限。先覆盖已有的可靠输入和审批，再根据真实异步任务决定是否扩展执行协议。
- **保留 Orchest 的安全边界**。同 ID 改内容必须冲突。批准后仍要复核。派发后结果未知时禁止自动重派。优先解决离线审批者如何辨认操作、如何核对已有副作用。

[原文](https://x.com/i/article/2133061432275259392)与[早期对比](orchest-vs-pi-agent-gap-analysis.md)提供背景。Pi 有两条独立路径。[AgentSession 记录完成的消息](https://github.com/earendil-works/pi/blob/v1.8.0/packages/coding-agent/src/core/agent-session.ts#L1238-L1258)，[SessionManager 首次写文件有条件](https://github.com/earendil-works/pi/blob/v1.8.0/packages/coding-agent/src/core/session-manager.ts#L1200-L1219)。实验性的 [Durable Harness](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/README.md#L92-L138) 才把记录、文档和任务放在事务边界内。下文分别比较交互会话与持久工作，不把两套保证相加。

## 1. 四阶段已验证的能力与边界

以[原设计](../../todo/session-compaction-and-recovery.md)、[联合复查](../../review/session-recovery.md)和当前源码交叉核对。表中最后一列是宿主仍需处理的边界。

| 阶段与验收 | main 已具备的保证 | 仍需注意 |
| --- | --- | --- |
| [一 · 上下文压缩 #398](../../archive/iteration/context-compaction/verification.md) | [按键设置和撤销持续引导](../../../crates/orchest/src/run/handle.rs#L315-L392)，与一次性输入分开。[切分](../../../crates/orchest/src/run/compaction.rs#L47-L142)保留工具调用与结果配对、尾部更正。[请求前检查](../../../crates/orchest/src/run/actor.rs#L1564-L1640)允许紧急缩减，校验失败不提交候选历史 | 窗口未知时不能本地保证请求放得下。服务端明确报超窗会停止。压缩改变模型历史，原事件和工作记录仍在 |
| [二 · 只读检查 #405](../../archive/iteration/session-inspection/verification.md) | [快照](../../../crates/orchest/src/session/inspection/snapshot.rs#L31-L88)提供观察位置与耐久位置。[配置比较](../../../crates/orchest/src/session/inspection/description.rs#L10-L90)识别授权域、策略和工具版本变化。[用量报告](../../../crates/orchest/src/session/inspection/usage.rs#L19-L76)区分已结算与待核对 | 宿主要提供真实的域和版本。旧观察位置不能授权新执行。通用检查缺少可信时间，不能据此判断审批可用 |
| [三 · 可靠输入 #414](../../archive/iteration/reliable-input/verification.md) | [提交身份](../../../crates/orchest/src/session/input/identity.rs#L57-L90)包含模式和有序内容。[接收、撤回与纳入](../../../crates/orchest/src/session/input/projection.rs#L8-L65)分别留痕。[后续工作](../../../crates/orchest/src/run/input.rs#L92-L145)受前项终态约束，成功刷盘后可推进，失败或取消后保留队列供显式恢复 | 已接收不等于模型已看到。[收据](../../../crates/orchest/src/session/input/persistence.rs#L9-L78)便于查已知 ID。丢了本地 ID 清单的宿主缺少同一快照下的完整待办视图 |
| [四 · 持久审批 #423](../../archive/iteration/durable-approval/verification.md) | [首次派发前等待](../../../crates/orchest/src/run/approval.rs#L14-L81)保存 Hook 生效后的参数。[离线决定](../../../crates/orchest/src/session/approval/decision.rs#L58-L135)与[接管复核](../../../crates/orchest/src/run/approval.rs#L84-L203)分离，执行前检查权限、有效期、预算和参数完整性，先刷派发标记 | 普通 [resume](../../../crates/orchest/src/run/mod.rs#L268-L319) 不能绕过专门接管入口。持久等待只覆盖特定派发前审批，任意 Hook、重试审批、后台任务不自动获得相同语义 |

### 同一条会话验证了什么

[#425 的联合验收](../../archive/iteration/session-recovery-e2e/prd.md)把四项能力放进同一个 SQLite 会话实例。[测试按顺序核对事件](../../../crates/orchest/tests/approval_recovery/journey.rs#L247-L272)，其中最重要的是更正的接收和纳入分处派发两侧。

```text
第一次压缩 → 等待审批 → 接收更正 → 批准 → 派发 → 记录结果 → 纳入更正 → 第二次压缩
```

Rust 发起等待后退出，Python 用同一 ID 重发更正并批准，Node 用新观察位置接管，Rust 再次压缩。旧位置接管失败，工具只收到一次准备好的参数，模型在工具结果之后看到更正。**如果用户的本意是拦下这次操作，提交更正本身不会撤销原审批。** 宿主需要在派发前走拒绝或取消路径。这个区别应直接出现在待办视图里。

[强杀测试](../../../crates/orchest/tests/approval_recovery.rs)另行覆盖有副作用的窗口。下表按[外部调用流水](../../archive/iteration/durable-approval/verification.md)计数，避免只看最终模型回答。

| 退出点 | 接管所见 | 退出前调用 | 恢复新增 |
| --- | --- | ---: | ---: |
| 批准已保存，尚无派发标记 | Revalidate | 0 | 1 |
| 标记已保存，尚未进入工具 | Unknown | 0 | 0 |
| 外部已成功，结果尚未保存 | Unknown | 1 | 0 |
| 结果已保存，步骤尚未结束 | Settled | 1 | 0 |

中间两行的本地证据相同，外部事实相反。当前保证允许第一种情况下操作最终没有执行，换取第二种情况下不会自动执行两次。任何恢复建议都必须保留这一点。

## 2. AgentSession 还有哪些值得借鉴

### 2.1 让宿主看得见下一次输入边界

Pi 的[内部边界判断](https://github.com/earendil-works/pi/blob/v1.8.0/packages/coding-agent/src/core/agent-session.ts#L1074-L1108)在副本上推演消息、队列与继续条件。[steer 和 followUp](https://github.com/earendil-works/pi/blob/v1.8.0/packages/coding-agent/src/core/agent-session.ts#L2426-L2478)表达不同的插入时机，[队列查询](https://github.com/earendil-works/pi/blob/v1.8.0/packages/coding-agent/src/core/agent-session.ts#L2632-L2654)支持交互展示。这段推演属于活跃会话内部逻辑，不能当作崩溃后的公开恢复接口。

Orchest 已把可靠输入的时机落实到日志，仍有即时 [inject / steer](../../../crates/orchest/src/run/handle.rs#L381-L392) 等进程内通道。建议从现有投影派生按顺序排列的工作清单，每项给出提交 ID、所属工作、已接收或已纳入、下一个允许纳入的边界、阻塞原因和能否撤回。即时通道没有留下可恢复证据时，不应在重启后显示为已接收。预览不运行 Hook，不调用模型，也不承诺下一次请求的最终字节。

### 2.2 分开显示上下文占用和累计消耗

Pi [按保留条目构建上下文](https://github.com/earendil-works/pi/blob/v1.8.0/packages/coding-agent/src/core/session-manager.ts#L473-L509)，[摘要处理被拆开的轮次和文件操作](https://github.com/earendil-works/pi/blob/v1.8.0/packages/coding-agent/src/core/compaction/compaction.ts#L954-L1045)。最值得借鉴的是 [getContextUsage](https://github.com/earendil-works/pi/blob/v1.8.0/packages/coding-agent/src/core/agent-session.ts#L4454-L4498) 的有效期规则。压缩后尚无可信的新响应时，旧响应的 token 数不能代表当前上下文。

Orchest 的 [Compacted](../../../crates/orchest/src/session/log.rs#L384-L399) 保存替换后的消息，[请求估算](../../../crates/orchest/src/run/context_budget.rs)考虑工具定义和输出预留，累计预算另有结算依据。建议在只读视图中分别显示以下三组信息。

| 宿主问题 | 建议提供的证据 | 不能推导的结论 |
| --- | --- | --- |
| 哪段历史仍在模型上下文中 | 最近压缩序号、保留范围、摘要来源、持续引导的键。旧日志没有来源时明确标为未知 | 摘要文本足以逆推出原始范围 |
| 下一次请求还有多少空间 | 当前模型窗口、预留、估算依据、最近可比较响应的位置。压缩、切换模型或工具定义变化后重新判断有效性 | 上一轮实测值等于下一轮请求大小 |
| 已经消费多少预算 | 已结算位置、可关联的摘要和普通尝试、未确认步骤 | 未知费用按零计，或把已结算尝试再加一次 |

文件读写清单适合由了解工具语义的宿主补充。核心不应靠工具名猜测文件路径，也不应为了预览而在报告中复制完整消息。

### 2.3 只读历史可以先于可执行分支

Pi 的[分支历史](https://github.com/earendil-works/pi/blob/v1.8.0/packages/coding-agent/src/core/session-manager.ts#L1671-L1715)和[模型切换](https://github.com/earendil-works/pi/blob/v1.8.0/packages/coding-agent/src/core/agent-session.ts#L2707-L2726)面向交互。Orchest 可以先支持按历史位置解释当时的上下文，注明之后发生的审批和外部副作用。若将来允许从历史另起会话，只从已结算边界复制允许携带的对话，分配新实例并重新授权。不能复制待办、审批决定或执行权，也不能靠回退历史撤销已经发生的费用和写操作。

## 3. Durable Harness 的剩余差距

### 3.1 先把工作、阻塞原因和证据放到同一快照

Pi 的[任务图](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/src/harness/task-graph.ts#L28-L70)和[失败后排队策略](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/README.md#L263-L271)让宿主区分“等输入、等依赖、缺定义、前项失败”。Orchest 目前分别读取通用检查、输入收据和审批报告。若在两次查询之间另一进程批准或接管，宿主可能把旧的等待与新的派发拼在一起。即使位置相同，字段也有不同语义。

| 本机 SQLite 复现或源码路径 | 真实含义 | 宿主容易做出的错误判断 |
| --- | --- | --- |
| [通用调用状态](../../../crates/orchest/src/session/inspection/report.rs#L181-L198)显示 Settled | 找到匹配的 ToolResult。[闭合中断步骤](../../../crates/orchest/src/session/log.rs#L674-L696)也会补结果，已派发时可为 TOOL_OUTCOME_UNKNOWN | 工具已成功，或外部结果已明确 |
| [通用审批摘要](../../../crates/orchest/src/session/inspection/report.rs#L106-L122)显示 Unconfirmed | 通用折叠没有给出确认和时间判断。[审批专用报告](../../../crates/orchest/src/session/approval/report.rs#L24-L85)独立判断 Unknown、Expired、Waiting、Revalidate 等 | 看见等待记录就能批准，看见批准记录就能派发 |
| 收据为 Accepted，或观察位置领先于耐久位置 | 已接收与已纳入有不同序号，未确认的尾部可能丢失 | 模型已经处理，或者可以换新 ID 重试 |

**建议让一个读事务生成一份可解释的工作视图。** 复用会话实例、观察序号与耐久序号，按工作关联队列、审批、调用、配置差异和未确认用量。将“有无结果记录”“外部结果是否已知”“下一步需要什么证据”分开。缺时钟、缺配置或尾部未确认时给出具体原因。写入仍须取得独占权并重新检查位置、当前时间与权限，读视图不发放执行许可。

Pi [按会话与 requestId 查重](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/src/harness/submissions.ts#L226-L239)，该分支在类型相同时直接返回已有提交。Orchest 应保留更严格的内容冲突检查。Pi 允许失败后继续或撤回，Orchest 可以先把“前项失败，等待显式恢复”显示清楚，再评估是否需要新策略。

### 3.2 离线审批还缺可辨认的操作和参数保管规则

Pi 的 [beforeTool 等待](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/README.md#L786-L817)在唤醒后重新经过检查，并提醒后续参数改写会改变审批对象。Orchest 已在准备 Hook 后固定参数，审批键关联会话实例、请求与修订号。这一点值得保留。

现有 [View](../../../crates/orchest/src/session/approval/report.rs#L24-L38) 包含调用 ID、工作位置、期限与决定，但没有足够信息让只拿到报告的人辨别“发给谁、改哪个资源”。[参数文件](../../../crates/orchest/src/session/approval/options.rs#L37-L79)由宿主提供私有目录，写入明文 JSON 并校验摘要。摘要能校验内容，无法提供保密性。文件先保存，等待后发布，两步之间退出可能留下无引用文件。

- 让工具或宿主按白名单从最终参数生成脱敏说明，与审批修订、参数摘要、工具版本一起固定。仅向经过授权的审批者展示。通用检查继续隐藏参数、路径和凭据。无法生成可信说明时明确提示需要人工核对。
- 规定参数文件在等待、接管、结算及异常退出后的保留期。清理前排除正在发布、仍被引用或可能接管的文件。测试覆盖文件缺失、篡改、跨进程读取和清理竞争。不能通过重跑准备 Hook 或读取模型原始参数来补文件。

### 3.3 给重复崩溃设上限，给宿主明确的唤醒条件

Pi [打开调度器](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/src/harness/scheduler.ts#L479-L515)时对中断任务累计重启次数，只读打开不会接管。[生成恢复](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/src/harness/generation.ts#L568-L630)单独处理被打断的模型请求。[唤醒通知](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/src/harness/scheduler.ts#L564-L586)把活跃状态和最近时间交给宿主，关掉进程后仍需要外部机制再次打开它。

Orchest 的 [Supervisor](../../../crates/orchest/src/run/supervisor.rs#L235-L262) 和[模型尝试计数](../../../crates/orchest/src/run/actor.rs#L1292-L1365)约束当前执行。已有步骤与预算限制，但如果每次都在同一步结算前退出，进程内计数无法单独限制跨进程反复接管。建议按工作和尝试记录中断次数、上次原因及下一次允许时间。只有获得执行权并确认上次尝试中断才计数。独立列出可能已产生费用的请求，到上限后保留后续输入，等待人工决定。

第一版唤醒提示只需区分可推进、等待决定、到期需复查、缺配置、需要外部核对。审批到期只能改变可用性，不能触发批准。宿主负责跨会话索引、定时器与进程拉起。通知丢失后重读即可重建提示。

### 3.4 异步工具先支持核对，再讨论持久任务图

Pi 的[挂起与检查点](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/README.md#L395-L435)能保存等待条件和工具进度。[工具恢复](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/src/harness/tool.ts#L231-L266)仅在历史和当前策略都声明 safe 时允许相应重跑。Orchest 的 [Webhook 与轮询](../../../crates/orchest/src/run/tool_exec.rs#L42-L139)服务于活跃执行。仅凭派发标记和参数形状，进程退出后无法推断外部作业 ID。

若宿主确有长任务，先为明确支持查询的工具保存受保护的关联标识、检查点版本和下一次查询条件。重启后只查询原作业。外部已接收但本地没拿到 ID 时，只有外部系统支持按预先约定的幂等键查询才可能消除歧义。查不到可靠证据就保留 Unknown。禁止把“恢复查询”实现成“重新提交”。

Pi 的[子任务所有权与等待](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/README.md#L876-L976)值得以后参考。Orchest 当前的[子运行注册](../../../crates/orchest/src/run/handle.rs#L88-L153)服务于进程内控制。遵循 [ADR-0005](../../adr/0005-host-integration-contract.md)，持久委派优先由宿主或生态包验证。等出现多个独立等待、汇合和取消传播的真实需求，再决定核心需要哪些最小事实。

## 4. 长会话读取成本

[SQLite 检查](../../../crates/orchest/src/session/sqlite/inspect.rs#L60-L154)读取事件并重建报告，[输入查询](../../../crates/orchest/src/session/input/persistence.rs#L37-L78)也需要重建投影。压缩后的模型请求可以很短，读日志仍要处理旧事件。Pi 的[按游标续读](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/src/harness/transcript.ts#L89-L100)和[订阅语义](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/README.md#L581-L631)可供参考，尤其要区分实时显示的变化与已经持久提交的事实。

本次在 macOS arm64 上用临时 Rust 程序测量未优化构建。每个规模单独新建文件 SQLite，写一条 RunStarted，每步依次写 StepStarted、含 128 个 ASCII 字符的 AssistantMessage、StepEnded，统一刷盘。复用只读连接，预热一次后取 11 次 inspect_session 的中位数，每次核对观察序号。计时不含建库、写入和打开读者。

| 事件数 | 31 | 301 | 3,001 | 15,001 |
| --- | ---: | ---: | ---: | ---: |
| 中位耗时（毫秒） | 0.185 | 0.982 | 9.372 | 48.974 |

另在最小样本追加一次含 ToolUse 的步骤和派发标记，不执行真实工具，调用 close_interrupted_step 后刷盘。重读得到 Settled，补写结果码为 TOOL_OUTCOME_UNKNOWN，复现了第 3.1 节的区别。

这组数据只说明该夹具下读取成本随历史增长。没有测量发布构建、并发写入、大参数、跨语言序列化或 Pi 性能。建议先合并重复读取，再用真实负载判断是否需要增量投影。若引入游标，必须绑定实例和版本，遇到缺口或实例替换回退全量重建，不能把订阅通知当作恢复日志。

## 5. 建议顺序与验收门槛

以下均为候选工作，尚未列入排期。先扩展现有只读投影，避免创建第二套可写状态。

| 优先级 | 最小交付 | 能证明改进的反例测试 |
| --- | --- | --- |
| P0 | 一次读取返回待办、输入边界、审批、调用结果可信度和阻塞原因 | 丢掉宿主的 ID 缓存，重开 #425 的等待点。并发批准时只返回一致的旧或新快照。闭合后仍可识别未知副作用。三端结果一致，零写入、零模型调用 |
| P0 | 离线审批的受控说明与参数生命周期 | 同名工具指向两个目标，授权者能辨别，普通报告不泄密。替换参数或旧修订后零派发。保存后立即强杀，清理不误删有效等待 |
| P1 | 上下文来源与用量有效期 | 压缩后立即检查，保留累计消耗，旧占用失效。更换模型后按新窗口重估，缺证据时返回未知 |
| P1 | 跨进程中断计数与唤醒提示 | 在同一模型请求结算前连续强杀，到上限停止。只读打开不计数，漏掉通知后仍能重建等待条件，审批过期零派发 |
| 按需求 | 外部作业核对、增量读取、持久委派分别验证 | 外部成功后强杀只查不重提。增量与全量逐前缀一致。父任务取消只影响所属子任务，已经完成的子任务不重跑 |

## 6. 本次验证范围

核对 Pi v1.8.0 标签源码，未运行 Pi。Orchest 在上述 main 提交运行以下测试，按顶层测试汇总，517 通过、0 失败、1 忽略，不重复计入强杀夹具的子进程。

```sh
CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 \
cargo test --locked -p orchest --features sqlite-session,session-evidence \
  --lib --test context_compaction --test session_inspection \
  --test reliable_store --test reliable_input --test reliable_recovery \
  --test durable_approval --test approval_dispatch --test approval_recovery \
  --test approval_store
```

本轮运行了 Rust 四阶段联合路径及进程中断测试。忽略项为需要安装 Python 和 Node 包的 cross_language，跨语言结论沿用 [#425 的 Linux CI](https://github.com/jianantian/orchest/actions/runs/50098568258/job/154470608679) 与[归档验收](../../archive/iteration/session-recovery-e2e/prd.md)。未重跑完整工作区、真实模型摘要质量评估或断电实验。
