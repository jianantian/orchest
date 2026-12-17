# 002 只读审批检查与恢复判定实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §5](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 `crates/orchest/src/session/inspection/{report,snapshot,description}.rs`、`crates/orchest/src/session/sqlite/inspect.rs` 与 `crates/orchest/src/session/input/persistence.rs`。

## 变更文件

修改 `crates/orchest/src/session/inspection/{mod,report,snapshot}.rs`，新增同目录 `approval.rs`，扩展 `crates/orchest/tests/session_inspection.rs`。

## 实施步骤

1. 定义只包含展示字段的报告类型，避免直接序列化内部事实。将稳定请求身份与仅用于条件接管的 observation 分列。
2. 在同一快照上读取事实及持久前缀，复用第三阶段持久证明。保持普通 SessionReader 未声明的耐久位置为未知。
3. 按 001 的投影生成状态。用固定时钟比较截止前、恰好截止、截止后三个样本，查询不写过期事件。
4. 构造含秘密哨兵的样本与计数型 reader，校验序列化结果、数据库字节、调用次数和并发快照一致性。

## 验证

运行 `cargo test -p orchest session::inspection` 与 `cargo test -p orchest --features sqlite-session --test session_inspection`。断言读取前后写入及参数解析计数均为零。
