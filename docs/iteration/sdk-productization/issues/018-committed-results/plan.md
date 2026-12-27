# P3.1 实施步骤

1. 阅读 [P3.0 实验](../017-execution-evidence/verification.md)、[宿主契约](../../../../adr/0005-host-integration-contract.md)、[宿主基线](../011-host-completion/spec.md)，核对 galac 任务、对话和委托决策的实际来源。
2. 在 crates/orchest/src/session 下复用现有快照、地址和投影规则，定义范围、终态和错误。以不完整确认、替换实例、坏序列、恢复与迟到事件验证边界。
3. 在 crates/orchest/src/bindings 统一外部请求与响应。更新 orchest-py、orchest-node 和 python/orchest、js 的导出与声明。绑定只转换语言数据。
4. 在 crates/orchest/tests 添加同文件跨语言测试，用 scripts/verify-sdk.sh 验证安装后的包。对照公开版消费者复跑双回答实验。
5. 更新使用指南、变更记录、产品路线图和本目录验证记录，运行 scripts/verify.sh 与 CI。
