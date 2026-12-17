# 实施计划

先读 [联合复查](../../../../../review/session-recovery.md)、四阶段归档验收、context_compaction.rs、approval_recovery.rs 与 SDK 工作流。

1. 在 crates/orchest/tests 下复用 approval_support，配置真实压缩，记录摘要和普通请求，关闭并重新打开 SQLite。
2. 在 fixtures/approval 下接入安装后的 Python 和 Node，检验更正判重、旧观察拒绝和实际请求顺序。用 Rust 触发下一轮压缩并重放全量日志。
3. 在 .github/workflows/sdk.yml 复用已安装的包。更新复查记录，执行 WORKFLOW.md 四项检查和隔离安装包测试。
