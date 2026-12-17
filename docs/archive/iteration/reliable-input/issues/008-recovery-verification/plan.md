# 008 崩溃恢复与跨端验收实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §4](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 [工作流](../../../../../../WORKFLOW.md)、[验证指南](../../../../../../.agents/skills/verify-orchest/SKILL.md)、[第二阶段报告](../../../session-inspection/verification.md) 和 `.github/workflows/sdk.yml`。

## 变更文件

新增 `crates/orchest/tests/reliable_recovery.rs` 和 `docs/archive/iteration/reliable-input/verification.md`，复用 reliable_store.rs、reliable_input.rs 和共享 SDK 夹具。同步 `docs/archive/iteration/reliable-input/prd.md` 的验收证据。

## 实施步骤

1. 用父进程控制子进程退出，在确定的存储与模型闸门发送就绪信号。父进程强制终止并等待退出，避免 Drop 正常收尾掩盖问题。
2. 每个退出点独立建库，记录退出前已发回执，重开后先查询再重试，对比日志、派生状态和 adapter 输入。SQLite 若已在 append 提交，单独记录该证据。
3. 切换延迟刷盘后端重复关键路径。固定并发顺序，分别记录竞争双方结果、持久前缀及是否出现下一次调用。
4. 运行完整门禁和安装包矩阵，按退出标准归档证据。区分本地结果、远端 CI 和尚未执行项，仅勾选已验证条目。

## 验证

运行 `cargo test -p orchest --features sqlite-session --test reliable_recovery -- --nocapture`，再执行 `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --check` 与 `bash scripts/lint-check.sh`。对照 SDK 工作流核验安装包测试。
