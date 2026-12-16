# 005 证据、恢复与对照验收实施计划

## 先读文件

先读[本项规格](spec.md)、[PRD](../../prd.md)、[设计 §2](../../../../todo/session-compaction-and-recovery.md)和仓库根目录的 `CONVENTIONS.md`。前置依赖为[004](../004-preflight/spec.md)。下列源码路径相对 `crates/orchest/src/`。

- run/evidence_test.rs、run/checkpoint_tests.rs、session/evidence/outcome.rs、session/evidence/lineage.rs 和 session/sqlite.rs。
- [Session 证据 PRD](../../../../archive/iteration/session_evidence/prd.md)、[开发流程](../../../../../WORKFLOW.md)。

## 变更文件

- run/evidence_test.rs、run/checkpoint_tests.rs、run/tests.rs。缺少观测时补 session/evidence/lineage.rs 和 run/compaction.rs。
- 本迭代新增 verification.md 记录验收。按实际公开入口补 docs/guide/ 下对应指南和 Python、Node 测试。

## 实施步骤

1. 固定历史、模型响应、工具输出与更正顺序，保存基线提交和负载。将临时资料与不可重建的用户原话分开断言。
2. 用 adapter 捕获和日志重放独立核对摘要次数及应用位置。覆盖失败、取消、重试和不同 feature 组合。
3. 以临时 SQLite 文件跨连接重开，核对消息、活动指令、工具 ID 和已有授权。分别验证同窗口与小窗口，不把未 flush 的可读记录当成持久保证。
4. 在相同环境预热后重复测量，报告样本数、中位数和范围，注明无法测量的缓存或费用。若正确性不成立，不据此推荐重建路径。
5. 核对 001 至 004 的验收与变更记录，执行受影响 SDK 的安装测试和合并检查，将证据写入验收报告。

## 验证

```sh
cargo test -p orchest --lib --features sqlite-session
cargo test -p orchest --lib --features sqlite-session,session-evidence
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
bash scripts/lint-check.sh
```

逐条对照 spec，记录测试名、预期与实际结果。按 PRD 处理用户可见变更和合并检查。
