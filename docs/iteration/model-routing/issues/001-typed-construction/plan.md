# 001 实施步骤

## 先读文件

[PRD](../../prd.md)、[详细设计](../../design.md)、[本任务规格](./spec.md)及[总计划](../../plan.md)中对应的前置任务。核对下列文件的现有实现和测试。

## 变更文件与依赖

从 main 开始。修改 `orchest-provider/src`、`orchest-provider-core/src/registry.rs` 及 stream tier 的 ASR 注册。先接阿里云流式 ASR。

## 步骤

1. 为现有构造入口增加请求捕获和工厂计数测试。
2. 在 umbrella 内按服务分派到私有的强类型工厂，保留旧入口对照。
3. 对比新旧请求、构造耗时与分配，记录是否满足推广条件。
4. 逐项核对[验收条件](./spec.md)，在关联 issue 记录验证命令和结果。
