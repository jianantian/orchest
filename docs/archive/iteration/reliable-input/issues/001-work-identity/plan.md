# 001 工作身份与提交等价规则实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §4](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 `crates/orchest/src/session/inspection/snapshot.rs`、`crates/orchest/src/run/mod.rs`、`crates/orchest/src/run/supervisor.rs` 和 `crates/orchest/src/session/log.rs`。

## 变更文件

新增 `crates/orchest/src/session/input/mod.rs`、同目录 `identity.rs` 和 `tests.rs`，在 `crates/orchest/src/session/mod.rs` 组织模块。

## 实施步骤

1. 列出初次启动、续跑、显式新输入和 worker 替换的调用路径。将工作起点、当前启动位置和提交 ID 分型，保留不可判定分支。
2. 定义更正与后续输入两种载荷，固定规范化版本、字段编码、摘要算法与引用校验。比较完整语义，排除传输重试字段。
3. 以表驱动方式实现访问检查之后的判定顺序，覆盖已结束、已撤回、跨实例和无目标。把相同判断用于后续在线与离线入口。

## 验证

运行 `cargo test -p orchest session::input`，逐字段变更固定向量，并以同 run_id 不同起点验证目标冲突。
