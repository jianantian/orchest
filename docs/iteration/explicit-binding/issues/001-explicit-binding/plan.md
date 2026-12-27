# 实施计划

阅读 routing/{mod,plan,bind,target}.rs、messages.rs、responses/mod.rs 和 model_protocols.rs。

1. 在 routing/mod.rs 导出 explicit.rs 的绑定函数，在 target.rs 复用认证头和隔离客户端。
2. 在 bind.rs 共享适配器构造和错误过滤，保留原有 Plan 校验。
3. 在 model_protocols.rs 注册独立测试模块，复用本地 HTTP 和工具回放夹具。更新 CHANGELOG.md。
4. 验证两种协议的请求与失败路径，运行工作区测试、格式和 lint 检查。
