# 实施步骤

1. 核对运行循环、重试、摘要、Session evidence 的尝试记录与现有 host_diagnostics。对照 galac 准入与结算顺序。
2. 在 run 模块定义每次适配器尝试的元数据和读取入口。普通调用与摘要共享生成逻辑，证据复用同一身份，原导出保持兼容。
3. 通过公开 Rust 消费者验证无存储、并发与失败路径，补充运行证据、恢复和摘要的 ID 断言。用隔离宿主对照原始与脱敏错误。
4. 更新运行诊断指南、路线图和变更日志，运行本地检查及三端验证。

## 文件与检查

- 阅读 `crates/orchest/src/run/{actor,compaction,retry}.rs`、`session/evidence/{outcome,lineage,metadata}.rs` 和 `examples/rust/resilience/host_diagnostics.rs`。核对 SDK 对一次步骤、一次适配器尝试及一次完成事件的定义。
- 修改 `run/{attempt,mod,actor,compaction}.rs` 与 `session/evidence/{mod,outcome,lineage}.rs`，同步相关运行测试、`crates/orchest/tests/model_attempt.rs`、`scripts/sdk-candidate/rust.sh`、诊断指南、路线图和变更日志。
- 执行 `cargo test -p orchest --test model_attempt`、`cargo test -p orchest --features session-evidence,sqlite-session --lib --test model_attempt`、可选证据功能的 Clippy 和 `./scripts/verify.sh`。
