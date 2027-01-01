# 003 只读快照与会话实例实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §3](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读 `crates/orchest/src/session/{store,sqlite,log}.rs`、`crates/orchest/src/bindings/session.rs`、`crates/orchest/src/session/evidence/binding.rs`。区分证据使用的首个 run_id 和存储代际。

## 变更文件

更新 `crates/orchest/src/session/{mod,store,sqlite}.rs`，新增 `crates/orchest/src/session/inspection/snapshot.rs` 和 `crates/orchest/tests/session_inspection.rs`。在 `crates/orchest/src/run/actor.rs` 核对新建与恢复写入路径。

## 实施步骤

1. 先写计数后端和并发屏障测试。将只读能力独立于完整 SessionStore，旧实现不因缺少新方法而编译失败。
2. 在内存同一临界区、SQLite 同一写事务分配新实例。仅写路径处理兼容存储结构，重复 put_meta 不重置身份。存储范围使用不含路径和凭据的稳定标识。
3. 复用只读打开与文件身份检查，移出 evidence 专属条件。SQLite 在阻塞线程读事务内取元数据及有序行，验证行键、列序号和载荷一致。自定义后端不能证明一致前缀时返回冲突。
4. 先验证 schema 与归属，再调用 001、002。映射操作系统和数据库错误，屏蔽 SQL、绝对路径和解析片段。用独立连接验证不调用 open_for_sdk、init 或 flush。

## 验证

执行 `cargo test -p orchest --features sqlite-session --test session_inspection`，再加入 `session-evidence` 重跑。另以 `cargo test -p orchest --lib session::` 验证默认构建。用独立进程持锁，按屏障交错读写，避免依赖 sleep。
