# P0 · 公开执行契约与独立验收

[迭代验收表](../../prd.md#3-整体验收表) · [复现说明](../../../../../examples/sdk-maturity/README.md#在仓外复现) · 0.8.0

## 开发者面对的选择

| 意图 | Rust | Python | Node / TypeScript | 能确认什么 |
|---|---|---|---|---|
| 只要模型返回一次文本或 JSON 对象 | `atomic::complete` | 同步 `complete` | 异步 `complete` | 返回文本或模型错误。JSON 对象约束不包含业务规则 |
| 启动可交互执行 | `AgentRun::start` | `Agent.start_run` | `Agent.startRun` | 取得控制和事件入口。开始事件不保证后续输入已接纳 |
| 提交需可靠跟踪的输入 | `reliable_input` | `reliable_input` | `reliableInput` | 按输入 ID 查状态。需要会话支持，接纳和被采用分开判断 |
| 取消并读取根结果 | `cancel`，排空后 `outcome()` | `cancel`，排空后 `await run.wait()` | `cancel`，排空后 `await run.wait()` | 取消请求和终止事实分开。审批等待保留待处理状态，缺失结果不推断成功 |
| 查找已提交的回答 | `read_results` | `read_results` | `readResults` | 指定会话地址和已确认范围内的终态，无需重启执行 |
| 从已核对的会话继续 | `AgentRun::resume` 等 | `resume_session` | `resumeSession` | 启动后续工作。须由宿主先核对权限、业务版本、待审批请求与未决效果 |

接口核对依据包括 [Rust 控制](../../../../../crates/orchest/src/run/control.rs)、[根结果](../../../../../crates/orchest/src/run/outcome.rs)、[Python 声明](../../../../../python/orchest/__init__.pyi)、[Node 声明](../../../../../js/index.d.ts)。表中列的是公开入口，实测覆盖如下。具体会话、存储与工具能力按配置核对。

## 决策

1. **保留轻重两种入口。** 单次响应不创建 Run。完整的 JSON 对象也可能包含未授权选项。SDK 保证响应格式，调用者检查业务取值。结构化运行另有 schema 契约，见[完成指南](../../../../guide/run-completion.md)。
2. **保留各语言习惯，明确等待对象。** Rust 的 `RunHandle::wait(self)` 只等任务退出且消费句柄。绑定的 Run.wait 返回根结果。已在指南区分，并用各端实际入口对照。Rust 的实时输入票据没有被描述为三端共有能力。
3. **分开恢复、读取与交换。** Run 是执行，Session 是可回开的历史，Context 是一次模型可见的输入。读取终态不产生新执行。ATIF 是选择性导出的记录，不能替代原会话或充当恢复授权。
4. **保留 SDK 与业务的边界。** 一次运行可能有多次尝试和多份回答。费用、接纳与外部效果需要独立凭据。没有证据支持把业务任务、跨层调度或全局重试策略塞入核心。

## 可重复证据

最初导出 Orchest 示例、测试、package.json 和工具锁文件。按 [#521](../005-isolated-tooling/spec.md) 复查后，仅导出示例和测试。执行目录中没有 Git 工作树、产品源码或 Rust SDK 实现。macOS arm64，使用注册表缓存。消费项目安装三端公开包 0.8.0。HTTP 只请求本机服务。此前的[产品快照](../002-host-baseline/results.md)未参与执行。

| 范围 | 本次结果 | 仍不能据此推断 |
|---|---|---|
| 单次结构化调用 | 三端各 6 组、6 次请求。正常与再次调用均可接纳。截断返回 atomic_incomplete，坏 JSON 和数组返回 invalid_json_object，另一个合法对象由调用者拒绝 | 所有供应商都支持同一种请求格式 |
| 流式对话 | 三端各 9 组、11 次请求。包括截断、取消、损坏事件、断流重试和失败后再次调用 | 所有 UI 和外部操作都已实现幂等交付 |
| 输入、工具、审批、恢复及补读等契约 | 原有 17 项和 7 个审批恢复入口通过，包含子进程辅助入口。跨语言核对审批允许、拒绝和 11 组结果页或错误 | 每端都独立执行了全部 Rust 用例，或此次重做了历史版本升级 |

这些是可重复的契约检查。未采集外部账单、生产负载和接入工时。下一轮优先记录开发者能否仅凭指南选对入口、解释未完成原因并安全释放资源。若问题只出在文档或样例，优先在对应入口修正。
