# 001 子 Agent 只继承完整历史 · 实施计划

## 先读

[委派实验](../../../../research/orchest-context-probes.md)、`crates/orchest/src/tool/mod.rs` 和 `crates/orchest/src/run/compaction.rs`。

## 预计修改

`crates/orchest/src/tool/agent_as_tool.rs`、`crates/orchest/src/run/actor.rs`、`crates/orchest/tests/v03_runtime.rs`、`CHANGELOG.md`。

## 实施步骤

1. 用现有实验构造父子模型测试，先记录未修复时子级收到的消息。
2. 统一串并行路径的历史边界，排除开放调用，按角色与调用 ID 校验完整组，再应用深度与可见性限制。
3. 覆盖混合消息、多个并行结果和压缩后委派。复跑旧 Fork、Fresh 和空父上下文测试，记录行为变化。
