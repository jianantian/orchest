# 006 同一步逐调用恢复与输入衔接实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §5](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 `crates/orchest/src/session/log.rs` 的 close_open_step、closure_result 和 ToolResult 投影，`crates/orchest/src/run/actor.rs` 的 build_startup_log、log_landed_results 与 append_tool_results，以及 `crates/orchest/src/run/{input,supervisor,compaction}.rs`。

## 变更文件

新增 `crates/orchest/src/session/approval/recovery.rs`，修改 `crates/orchest/src/session/{log,inspection/report}.rs`、`crates/orchest/src/run/{actor,approval,mod,supervisor}.rs` 和 `crates/orchest/tests/durable_approval.rs`。核对 `crates/orchest/src/session/evidence/lineage.rs`。

## 实施步骤

1. 从原 AssistantMessage 建立有序调用清单，独立关联决定、标记与结果。不能以工具名或最新启动替代原调用身份。
2. 先生成无副作用的恢复计划。保留仍待答复项，已结算项跳过，未知和未开始项用现有错误编码补齐。只让满足前置条件的 B 进入 005。
3. 在日志重放与实际请求构造两端核对原始顺序，必要时单独投影已结算结果。补写每一项后中断，检查重入和证据位置。
4. 在步骤闭合后交还正常循环，核验更正、压缩、预算与后续队列。记录哪些组合来自实际调度，哪些只用于兼容性投影。

## 验证

执行 `cargo test -p orchest --features sqlite-session --test durable_approval --test reliable_input`、`cargo test -p orchest session::log` 和 `cargo test -p orchest --features session-evidence`，比较消息顺序和外部调用次数。
