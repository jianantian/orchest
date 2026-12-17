# 002 普通请求与摘要预算实施计划

## 先读文件

先读[本项规格](spec.md)、[PRD](../../prd.md)、[设计 §2](../../../../../todo/session-compaction-and-recovery.md)和仓库根目录的 `CONVENTIONS.md`。前置依赖为[001](../001-instruction-lifetime/spec.md)。下列源码路径相对 `crates/orchest/src/`。

- run/actor.rs 的 backfill_context_window_size、estimate_context_tokens、dispatch_model_call。
- run/config.rs、tokenizer.rs、run/compaction.rs 和 [ModelSpec](../../../../../../crates/orchest-protocol/src/types.rs)。

## 变更文件

- run/actor.rs、run/compaction.rs、run/config.rs。抽取私有 run/context_budget.rs 并在 run/mod.rs 注册。
- 新增模块内边界测试及 run/tests.rs 的实际请求对照。

## 实施步骤

1. 梳理请求选项和模型默认值的真实来源，先写表驱动边界测试，明确未知值表示。
2. 构造只接收实际请求组成的估算器，使用受检算术，分别报告输入、输出预留、工具与开销。
3. 让普通请求和摘要构造器共享预算计算，保留摘要包装和工具集差异。此步先产出判断，004 负责处置。
4. 对比手算夹具与捕获的 adapter 参数，覆盖模型切换、工具定义变化及无窗口声明。

## 验证

```sh
cargo test -p orchest --lib context_budget
cargo test -p orchest --lib context_window
```

逐条对照 spec，记录测试名、预期与实际结果。按 PRD 处理用户可见变更和合并检查。
