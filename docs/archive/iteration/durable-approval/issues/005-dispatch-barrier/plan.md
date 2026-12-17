# 005 接管复核与首次派发屏障实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §5](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 `crates/orchest/src/run/actor.rs` 的 Checkpoint::due、BeforeDispatch、decide_permission 与 RetryHint::Caution 分支，`crates/orchest/src/tool/{registry,policy}.rs`、`crates/orchest/src/budget.rs` 及 `crates/orchest/src/session/inspection/description.rs`。

## 变更文件

扩展 `crates/orchest/src/run/{approval,actor,mod,tool_exec}.rs` 与 `crates/orchest/src/session/approval/projection.rs`，新增 `crates/orchest/tests/approval_dispatch.rs`。

## 实施步骤

1. 为显式继续增加实例和最新位置条件。先按账本返回已有结果、未知或待核实，确保这些分支无需再读参数。
2. 抽取复核函数。对比授权域、策略和工具版本并按当前有效调用重新判权；在参数读取等异步操作后、写标记前再次检查截止时间、取消与预算。
3. 在串行决策内写与尝试绑定的派发标记，强制跨越持久屏障。工具执行期间不持有阻塞取消的内部互斥锁。复用既有执行、错误分类和结果路径。
4. 记录工具结果及结算关联后再允许推进。用独立计数器验证刷盘三分支，覆盖拒绝、过期、撤销、预算耗尽和批准后策略变化。

## 验证

执行 `cargo test -p orchest --features sqlite-session --test approval_dispatch --test approval_store` 和 `cargo test -p orchest cancel`。每个拒绝路径同时断言零工具启动事件和零外部记录。
