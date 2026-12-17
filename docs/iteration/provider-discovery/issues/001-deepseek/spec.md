## 场景
Rust 调用方希望发现当前凭据可见的 DeepSeek 模型，包括静态目录尚未收录的 ID。#389 已提供 OpenAI 和 Anthropic 的按需分页发现。c20e32a 的 ModelDiscovery 尚未支持 DeepSeek。

## 范围和验收
- [ ] 复用公开 discovery 接口，按 [DeepSeek Lists Models](https://api-docs.deepseek.com/api/list-models/) 支持 GET /models，保持原始模型 ID 和 provider 身份。
- [ ] 保留展示名、上下文与输出上限、输入输出类型、协议能力和 effort 等已返回信息。缺字段保持未知，未知枚举可向前兼容。列出模型本身不证明它支持工具或某个 effort。
- [ ] 用本地 HTTP fixture 覆盖完整、部分、空列表、目录外 ID、错误响应、超时和独立凭据。错误和调试信息不泄漏 key。
- [ ] 明确展示 Rust 调用示例。普通显式模型调用不触发列表请求，发现失败不改变调用路由。复用现有目录外路由能力。

缓存周期、模型开放规则和终端用户偏好由调用方决定。

