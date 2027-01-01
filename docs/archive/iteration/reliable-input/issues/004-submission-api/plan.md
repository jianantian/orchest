# 004 Rust 提交、查询与撤回实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §4](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 `crates/orchest/src/run/actor.rs` 的 AgentMsg 和 persist_durable、`crates/orchest/src/run/handle.rs`、`crates/orchest/src/run/supervisor.rs` 与 `crates/orchest/src/session/store.rs`。

## 变更文件

新增 `crates/orchest/src/run/input.rs` 与 `crates/orchest/tests/reliable_input.rs`，修改 `crates/orchest/src/run/` 下的 mod.rs、actor.rs、handle.rs、supervisor.rs 和 `crates/orchest/src/session/mod.rs`。

## 实施步骤

1. 先写阻塞工具和并发调用用例，以闸门代替 sleep。在初次启动、显式新输入及续跑时写入 002 定义的工作关联，向宿主暴露当前工作标识。定义查询、提交、撤回的返回类型与可重试错误。
2. 让受监督运行持有唯一的日志写入顺序。用有界请求通道和单次响应把等待中的提交与检查点交给同一写者，禁止 worker 用旧副本覆盖新事件。
3. 将判重、目标校验、撤回及确认封装为串行操作。离线入口取得写权后调用同一逻辑，读路径仅使用 guarded_reader。
4. 处理启动失败、worker 交接与收尾时仍在排队的请求，用 002 的纳入操作驱动撤回竞争，005 再接入真实模型边界。分别验证未写入和已写入未应答两条恢复路径。

## 验证

运行 `cargo test -p orchest --features sqlite-session --test reliable_input`，并以 `cargo test -p orchest run::` 回归原控制接口。
