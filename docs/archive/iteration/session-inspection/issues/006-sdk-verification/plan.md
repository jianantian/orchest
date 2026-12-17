# 006 三语言接口与端到端验收实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §3](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读 `crates/orchest/src/{capabilities,bindings/session}.rs`、`crates/orchest-py/src/evidence.rs`、`crates/orchest-node/src/evidence.rs`、`docs/iteration/roadmap.md` 和 `WORKFLOW.md`。

## 变更文件

更新上述共享能力和绑定入口、两个绑定 crate 的 `src/lib.rs`、`python/orchest/__init__.py` 与类型桩、`js/index.js` 与声明文件。补 `python/tests/`、`js/tests/`、Rust 集成测试、`docs/guide/`、`CHANGELOG.md` 和 `CHANGELOG-SDK.md` 以及本阶段 verification.md。

## 实施步骤

1. 先写 Rust、Python、TypeScript 最小调用和错误示例。统一字段名映射、整数无损表示、未知与未比较值、错误码及观察条件的往返格式。
2. 在共享 Rust 层实现只读打开与能力查询。绑定只做参数校验、异步桥接、类型和错误转换，不能调用 BindingSessionOptions::bind 启动写者来检查。
3. 用 001 至 005 的共同样本生成临时 SQLite 数据库和预期报告。固定事件时间和标识，使用可控故障模拟权限和冲突。比较语义字段并检查脱敏，不能过滤掉真实差异。
4. 在仓库外安装 wheel 和 npm 包，运行两端测试和 TypeScript 编译。用独立进程验证只读、并发、资源释放及显式恢复，分别打开和关闭 evidence。
5. 写验收报告，记录提交、平台、命令、失败与跳过项。固定短日志和长日志样本，预热后重复测量读取耗时与已有恢复路径相对基线的变化。逐项核对 PRD 退出标准。

## 验证

按 [工作流](../../../../../../WORKFLOW.md) 执行以下检查，并用 [verify-orchest](../../../../../../.agents/skills/verify-orchest/SKILL.md) 验证安装包和跨进程恢复。新增只读夹具必须实际通过公开接口运行。

```sh
cargo test -p orchest --features sqlite-session
cargo test -p orchest --features sqlite-session,session-evidence
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
bash scripts/lint-check.sh
```
