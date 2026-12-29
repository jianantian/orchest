# #551 实施步骤

先读 [完成契约](../../../sdk-productization/issues/012-result/spec.md)、crates/orchest/src 下的 tool/mod.rs、run/actor.rs、run/actor/result.rs、run/input.rs 和 session/results.rs。

1. 用独立 Rust 消费者在正式包验证先交付、后推理失败。保留基线断言。
2. 在 ToolOutput 增加显式完成意图。运行时统一核对工具批次，复用完成提交逻辑。
3. 在 crates/orchest/tests 增加串行、并行、故障与会话回归。对照额外调用、回执和根结果。
4. 更新宿主指南、CHANGELOG.md、反馈 PRD 与路线图。记录工程结果，等待产品采用后按原口径复验。
