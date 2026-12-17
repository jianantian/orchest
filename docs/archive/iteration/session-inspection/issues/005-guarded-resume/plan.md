# 005 条件恢复与许可复核实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §3](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读 `crates/orchest/src/run/{mod,actor,permission_tests}.rs`、`crates/orchest/src/bindings/session.rs`、`crates/orchest/src/session/{log,sqlite}.rs`。对照恢复时的 flush、close_interrupted_step 与授权查询顺序。

## 变更文件

更新 `crates/orchest/src/run/{mod,actor,checkpoint_tests,permission_tests}.rs`、`crates/orchest/src/session/{store,sqlite}.rs`、`crates/orchest/src/bindings/session.rs`。在 `crates/orchest/tests/session_inspection.rs` 增加双进程场景。

## 实施步骤

1. 以公开 API 写出先检查后继续、带新输入、旧条件拒绝三条路径。为自定义后端定义可证明的单写保护，不能提供时显式拒绝条件恢复。
2. 复用 SDK 的 SQLite 写锁，避免内外层重复加锁。持锁重读身份和末序号，用同一份验证过的日志启动。检查失败在任何恢复写入、输入接收或 worker 启动之前返回。
3. 将许可与授予时有效的 004 描述关联。权限判断使用过滤后的许可集合，当前策略始终执行。覆盖普通恢复、带输入恢复和实际工具派发。
4. 用屏障控制竞争次序。核对失败前后事件字节、调用次数和资源释放，检查一方成功退出后另一方仍不能用旧条件写入。

## 验证

执行 `cargo test -p orchest --lib run::permission_tests`、`cargo test -p orchest --lib --features sqlite-session run::checkpoint_tests` 和 `cargo test -p orchest --features sqlite-session --test session_inspection`。分别验证同域、跨域、无证明、占锁与同序号重建。
