# P3.0 实施步骤

## 阅读范围

[宿主契约](../../../../adr/0005-host-integration-contract.md)、[产品方向](../../../direction.md)、[运行完成](../011-host-completion/spec.md)、[尝试关联](../014-attempt-identity/spec.md)、[正式包复验](../016-registry-070/spec.md)、[DSH](../../../../todo/session-evidence-dsh.md)、[Pi](../../../../research/sdk-comparison/orchest-vs-pi-1.8-session-durable.md)、[MiniMax Bunny](../../../../research/minimax-bunny-durable-execution.md)及[上下文研究](../../../../research/orchest-context-management.md)。复查三端公开声明、Session 存储和证据代码。对照宿主固定快照，公开复现不依赖宿主工作树。

## 修改范围与顺序

1. 在本目录记录范围、复现与验收。核对无持久会话的三个宿主入口和宿主任务轨迹草案。
2. 在独立目录运行正式包消费者，检查完整流、根结果、已提交记录和输入回执。用独立的合成 ATIF 文档检验格式与覆盖度。
3. 在本迭代的 execution-evidence.md 记录领域决策、来源与映射、反例和后续验收矩阵。更新 prd.md 与上层 roadmap.md。
4. 核对相对链接、代码锚点、版本和公开复现，运行仓库检查。只提交本轮文档。
