# 001 只读报告与执行事实

[阶段 PRD](../../prd.md) · [实施计划](plan.md) · 前置为[第一阶段验收](../../../../archive/iteration/context-compaction/verification.md)

## 背景

恢复会闭合中断步骤并追加 RunStarted。相同 run_id 可再次启动，重试也可能复用步号。只看最终消息列表会漏掉终态和被压缩覆盖的调用。

## 目标与范围

在 Rust 中定义 SessionInspection 和独立错误类型，先对已取得的元数据与事件做纯折叠。报告含 schema、会话定位、观察位置、最近启动、当前代理、步骤、调用与历史请求。位置证明、用量和配置分别由后续项填充。

终态只给种类、序号及安全枚举。标识与序号用于关联，不包含正文。开放步骤不能据此判断进程存活。历史请求不提供答复入口。

## 验收标准

- [ ] 同一前缀读两次报告相等。分别覆盖 RunEnded、RunFailed、RunAborted。同一 run_id 再次 RunStarted 且尚无终态时，启动序号更新，终态为空。
- [ ] 区分最近启动内的完成步和会话已结算位置。StepInterrupted 不推进完成步，重复步号以 StepStarted 序号区分。Handoff 后当前代理正确。
- [ ] 按启动位置、步骤实例与调用 ID 关联 ToolUse、ToolDispatched、ToolResult。一个步骤的三次调用可分别为未见派发、已派发未结算、已结算。未见标记不能证明没有副作用，跨步复用 ID 不串联。
- [ ] RequestOpened 有无对应 RequestResolved 均可查看历史状态，不宣称可答复。Compacted 后不从摘要伪造调用。历史未结算项和 InstructionChanged 的重放不被摘要抹掉。
- [ ] 将唯一标记分别写入用户与系统正文、答案、失败原因、工具参数和结果、审批内容、Hook 与凭据。报告序列化、调试输出和错误链中均找不到标记。
- [ ] 空事件、缺首条启动、断号、重复、倒序、错误归属和不支持的 schema 均不得产出可继续的报告。能识别的版本不支持与损坏分开。
