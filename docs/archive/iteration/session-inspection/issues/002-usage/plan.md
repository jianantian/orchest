# 002 已结算用量与未确认消费实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §3](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读 `crates/orchest/src/session/log.rs`、`crates/orchest/src/session/evidence/{records,lineage}.rs`、`crates/orchest/src/run/{actor,compaction}.rs` 和设计 §3.1。

## 变更文件

新增 `crates/orchest/src/session/inspection/usage.rs`，更新同目录 `report.rs`、`tests.rs` 和 001 的预算夹具。

## 实施步骤

1. 用真实事件顺序截取模型返回前、返回后、步尾结算后三个前缀，另构造交接和相同步号重开。
2. 从结算事件取快照而非累加快照。标明计量单位与来源，区分无记录、已知零值和不完整。
3. 为可选的可信尝试输入定义归属校验，绑定会话实例、启动和步骤位置，按尝试 ID 去重。普通 SQLite 不具备证明时直接返回未知。
4. 将需核对状态与单请求的上下文窗口预留分开。验证报告不会改变 BudgetUsage、发起重试或释放预留。

## 验证

分别执行 `cargo test -p orchest --lib session::inspection` 与 `cargo test -p orchest --lib --features session-evidence session::inspection`。逐字段比较相同前缀，覆盖证据缺页和重复尝试。
