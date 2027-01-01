# 002 实施步骤

## 先读文件

[PRD](../../prd.md)、[详细设计](../../design.md)、[本任务规格](./spec.md)及[总计划](../../plan.md)中对应的前置任务。核对下列文件的现有实现和测试。

## 变更文件与依赖

从 main 独立开始。修改 HTTP tier 的 catalog、chat、messages、providers 和 pricing。覆盖 `orchest/src/run` 和 budget 的行为测试。

## 步骤

1. 列出现有上下文、输出上限和成本的读取点及默认值。
2. 沿显式调用链传入可选事实，避免通过模型名补全未知值。
3. 对同一 ID 分别传两组事实并发调用，检查计费和上下文互不污染。
4. 逐项核对[验收条件](./spec.md)，在关联 issue 记录验证命令和结果。
