# 002 会话事件与状态重建实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §4](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 `crates/orchest/src/session/log.rs`、`crates/orchest/src/session/inspection/report.rs`、`crates/orchest/src/run/compaction.rs` 和 `crates/orchest/tests/session_inspection.rs`。

## 变更文件

修改 `crates/orchest/src/session/log.rs`、`session/inspection/report.rs`（相对同一 src），新增 `crates/orchest/src/session/input/projection.rs` 与相邻测试。同步会话格式版本校验点和序列化夹具。

## 实施步骤

1. 确认事件编码和旧读者遇到新事件的行为。为工作起点与续跑关联、接收、纳入、撤回及工作终态建立版本化样本。
2. 让日志应用函数先验证状态迁移，再同步更新消息与按 ID 的投影。终态引用工作，重放时解析其纳入集合及未纳入更正。
3. 将压缩窗口与提交历史分开。对每个截断位置比较增量应用和从零重放，注入缺引用、损坏与重复事实。
4. 枚举检查、证据、恢复中对 SessionEventKind 的匹配，避免把输入事实计作额外请求、步骤或用量。

## 验证

运行 `cargo test -p orchest session::` 和 `cargo test -p orchest --features sqlite-session --test session_inspection`，核对旧样本与每个新前缀。
