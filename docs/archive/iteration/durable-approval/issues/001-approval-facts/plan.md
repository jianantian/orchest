# 001 首次审批身份与事件重放实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §5](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

先读 `crates/orchest/src/run/request.rs`、`crates/orchest/src/session/log.rs`、`crates/orchest/src/session/input/projection.rs` 和 `docs/adr/0005-host-integration-contract.md`。

## 变更文件

新增 `crates/orchest/src/session/approval/{mod,facts,projection,tests}.rs`，修改 `crates/orchest/src/session/{mod,log}.rs` 及 `crates/orchest/src/run/request.rs` 中的身份分配。

## 实施步骤

1. 列出既有 RequestOpened、RequestResolved、ToolDispatched 和 ToolResult 的语义。定义新增版本与关联字段，避免同一派发或结果在账本计数两次。
2. 实现纯状态迁移，分别维护原调用顺序、请求修订和已见尝试。将决定与运行结算分开，保留历史决定供幂等查询。
3. 用两次启动、两个同名工具和同一逻辑调用的多次尝试构造黄金日志。逐条截断并重放，再篡改每类关联键验证拒绝。
4. 检查会话检查、用量与证据模块对新事件的匹配，确保旧日志的消息位置与计费不变。

## 验证

执行 `cargo test -p orchest session::approval` 和 `cargo test -p orchest --features sqlite-session --test session_inspection`，比较逐前缀重建的身份、状态与错误。
