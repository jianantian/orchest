# 006 实施步骤

## 先读文件

[PRD](../../prd.md)、[详细设计](../../design.md)、[本任务规格](./spec.md)及[总计划](../../plan.md)中对应的前置任务。核对下列文件的现有实现和测试。

## 变更文件与依赖

依赖 005。两端 Cargo 清单启用 gen。修改绑定、类型声明、包导出、python/tests、js/tests 和 SDK changelog。Rust 统一持有 adapter 并执行 submit、poll、fetch。

## 步骤

1. 以 Rust 测试向量固定两种语言的入参和异常映射。
2. 连接绑定与 Rust 入口，同步类型声明和示例。
3. 用实际构建的扩展分别运行正反例，不以 mock 替代 FFI。
4. 逐项核对[验收条件](./spec.md)，在关联 issue 记录验证命令和结果。
