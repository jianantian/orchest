# 实施步骤

1. 阅读运行控制指南、0.6.0 验收记录以及 galac 的 runtime、avatar_conversation 和 platform/avatar。
2. 在 crates/orchest/tests 添加外部消费者，使用临时工程对照 crates.io 0.6.0，以固定模型驱动真实工具和事件。
3. 隔离宿主主线，运行代理、对话与委托流程，更新产品化 PRD、路线图和验收记录。
