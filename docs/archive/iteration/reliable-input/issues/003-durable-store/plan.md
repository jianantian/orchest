# 003 单写约束与耐久证明实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §4](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 `crates/orchest/src/session/store.rs`、`crates/orchest/src/session/sqlite.rs`、`crates/orchest/src/session/sqlite/inspect.rs` 和 `crates/orchest/src/session/inspection/snapshot.rs`。

## 变更文件

修改上述存储与快照模块，新增 `crates/orchest/src/session/input/persistence.rs` 和 `crates/orchest/tests/reliable_store.rs`。

## 实施步骤

1. 先实现可独立控制可读与耐久位置的测试后端，默认能力关闭。定义写者返回的确认位置、证据适用实例与只读快照的关系。
2. 核对 SQLite 事务边界、同步设置和提交返回条件。证明已提交前缀可恢复，无法证明时保留未知。读取证据和事件使用同一快照。
3. 复用 acquire_writer 与实例核验，封装追加、冲突重载、确认及错误返回。写者可以重新确认现有事实，查询不得代做恢复。
4. 用独立连接和子进程测试锁释放与重开，故障注入覆盖每一类事实的刷盘失败。

## 验证

运行 `cargo test -p orchest --features sqlite-session --test reliable_store` 和 `cargo test -p orchest session::`。记录读写计数与两条位置，禁止用等待时间推断持久性。
