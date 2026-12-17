# 008 跨进程故障矩阵与阶段验收实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §5](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 [工作流](../../../../../../WORKFLOW.md)、[验证指南](../../../../../../.agents/skills/verify-orchest/SKILL.md)、`crates/orchest/tests/reliable_recovery.rs`、`crates/orchest/tests/durable_approval.rs` 和 `.github/workflows/sdk.yml`。

## 变更文件

新增 `crates/orchest/tests/approval_recovery.rs`、`crates/orchest/tests/fixtures/approval/` 下的跨端驱动和 `docs/archive/iteration/durable-approval/verification.md`。按需更新 SDK 工作流的夹具复制步骤和 `docs/archive/iteration/durable-approval/prd.md` 验收链接。

## 实施步骤

1. 为每个场景新建数据库与独立外部流水。工具按调用和尝试追加并刷盘，禁止夹具自身去重掩盖重复调用。父进程收到明确就绪信号后强杀并等待退出。
2. 固定权限、时钟与参数版本执行成功矩阵。每次恢复前后分别读取外部流水和会话事实，记录原始次数、增量、最终状态和模型请求。
3. 逐项翻转授权与存储条件。用真实调度测试可达路径，以构造日志覆盖无法由当前调度产生的混合前缀，报告分栏标注。
4. 从隔离安装目录启动不同语言的发起、答复和继续进程。验证接管前重新检查、跨端身份相等和哨兵脱敏。运行完整门禁，逐项链接证据。

## 验证

执行 `cargo test -p orchest --features sqlite-session --test approval_recovery -- --nocapture`、`cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --check`、`bash scripts/lint-check.sh`。补充安装包与跨语言驱动结果，分别列出本地和 PR CI 的覆盖范围。
