# 006 工作结算与后续输入实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §4](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 `crates/orchest/src/run/actor.rs` 的 build_startup_log、persist_terminal 和取消路径，`crates/orchest/src/run/supervisor.rs` 的 build_restart_args、`crates/orchest/src/run/mod.rs` 的 resume_inner 及 `crates/orchest/src/session/inspection/report.rs`。

## 变更文件

修改 `crates/orchest/src/run/` 下的 mod.rs、actor.rs、supervisor.rs、input.rs、checkpoint_tests.rs、cancel_tests.rs 及 `crates/orchest/src/session/input/projection.rs`，扩充 `crates/orchest/tests/reliable_input.rs`。

## 实施步骤

1. 区分新工作、重试启动与中断续跑。让启动事件可追溯到选定的队首 ID，在真正纳入前保留可恢复关联并处理撤回竞争。
2. 统一成功、失败及取消出口，写入带工作归属的终态。可靠路径消费持久确认结果，保留即时运行通知的原语义。
3. 在写权内检查前置终态和继续条件。成功路径与宿主显式继续共用选择逻辑，跳过已撤回项，不为一次调用批量启动多个工作。
4. 在终态前后和新起点与纳入之间截断重放，注入刷盘失败与 supervisor 重启。检查工具调用计数、未决更正、队首和终态引用。

## 验证

运行 `cargo test -p orchest --features sqlite-session --test reliable_input`、`cargo test -p orchest checkpoint` 和 `cargo test -p orchest cancel`，断言前项确认之前下一项模型调用数为零。
