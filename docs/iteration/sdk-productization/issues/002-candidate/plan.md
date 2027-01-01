# 实施顺序

1. 对照发布标签、主线和 P0.1。审查研究分支的 39c5cc5、aeac457，对照 crates/orchest/src/run/context、actor 和 events，提取产品改动和回归，更新上下文指南。
2. 复用 scripts/verify-sdk.sh 和 scripts/pack-node-sdk.sh，增加 scripts/sdk-candidate 下的版本隔离、制品构建、校验和及本地注册表验证。
3. 用公开包生成独立 SQLite 样本，复用 crates/orchest/tests/approval_recovery.rs 与两个绑定的测试。按版本分进程，记录执行次数及恢复后的状态。
4. 以外部 Rust 消费者及 galac-server 的真实依赖检查候选归档。核对模型路由和开启与关闭上下文的回归。执行 scripts/verify.sh。
5. 把证据和限制写入 docs/iteration/sdk-productization，附独立升级步骤，保持发布受单独流程控制。
