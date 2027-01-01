# 003 条件答复与写权移交实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §5](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 `crates/orchest/src/session/{store,sqlite}.rs`、`crates/orchest/src/session/input/persistence.rs`、`crates/orchest/src/run/input.rs`、`crates/orchest/src/session/inspection/snapshot.rs` 和 `crates/orchest/tests/reliable_recovery.rs`。

## 变更文件

新增 `crates/orchest/src/session/approval/decision.rs` 与 `crates/orchest/tests/approval_store.rs`，从 `crates/orchest/src/session/approval/mod.rs` 导出。共用存储逻辑放在 `crates/orchest/src/session/` 下，保持可靠输入判重独立。

## 实施步骤

1. 定义带实例、请求 ID、修订、决定和审计引用的命令。固定时间来源和可区分的忙、过期、失效、冲突及待核实结果。
2. 先检查访问权与实例，再判定已存在决定，最后检查新写入资格。把读取、判断、追加和确认包在同一写权周期，重试时保留原条件。
3. 用两个 SQLite 连接竞写相反决定、取消和同义重试。用受控后端制造写后断线、丢尾、延迟确认与序号冲突。
4. 断言各返回路径释放租约，旧 observation 不能再接管。核验答复路径模型、Hook、工具调用计数均为零。

## 验证

执行 `cargo test -p orchest --features sqlite-session --test approval_store --test reliable_store`，逐案核对决定条数、原始决定时间、写锁归属及持久位置。
