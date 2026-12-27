# 实施步骤

1. 阅读 [P2.0 对照](../011-host-completion/spec.md)、AgentRun 完成分支、工具校验与会话恢复、生成协议选项和绑定结果。
2. 用原版 Rust 输出格式、直接文本、模型 JSON 模式和工具回执进行对照。先在隔离快照检查是否仍需执行工具。
3. 在 run/config.rs 和 run/actor 下实现可选校验。将唯一键解析从 HTTP 适配器移至协议层复用。绑定仅映射配置。
4. 在 structured_completion、durable_approval、v07_integration 和两端 async_run 场景验证。更新 scripts/sdk-candidate 下的独立消费者和升级矩阵。
5. 对照宿主接入、真实调用和异常分支，记录未通过项。更新完成指南、路线图与两份变更日志。
