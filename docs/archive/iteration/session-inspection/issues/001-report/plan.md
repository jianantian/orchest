# 001 只读报告与执行事实实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §3](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读 `crates/orchest/src/session/{log,store}.rs`、`crates/orchest/src/run/{actor,request}.rs` 和 `docs/iteration/v2_0/issues/002-checkpoint-and-resume/spec.md`。对照 build_startup_log 的写入顺序。

## 变更文件

新增 `crates/orchest/src/session/inspection/mod.rs`、同目录 `report.rs` 与 `tests.rs`，从 `crates/orchest/src/session/mod.rs` 导出类型。公共夹具放在 `crates/orchest/tests/fixtures/session-inspection/`。

## 实施步骤

1. 先写两次启动复用 ID、并行调用部分结算、旧审批和压缩夹具。保存脱敏的期望字段与拒绝样例，供 006 复用。
2. 定义错误分类和字段白名单。归属由读取端传入的存储键、元数据和行键验证，事件载荷没有 session_id 时不得自行推断。
3. 复用 SessionLog::from_events 的连续性和投影规则，另从原事件取启动边界、终态和历史索引。保留历史记录的启动与步骤引用，不调用 close_interrupted_step。
4. 对照相同输入的正常投影，检查摘要、指令与交接。针对敏感标记做递归断言，禁止错误链携带原始载荷。

## 验证

执行 `cargo test -p orchest --lib session::inspection` 和 `cargo test -p orchest --lib session::log`。通过计数替身断言零模型、工具、写入和 flush。
