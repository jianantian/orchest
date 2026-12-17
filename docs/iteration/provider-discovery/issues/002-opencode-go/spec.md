## 场景
Rust SDK 使用者需要在相同的 OpenCode Go 供应渠道下发现和调用模型，保留渠道身份、模型原始 ID 和会话信息。参考 [Go](https://opencode.ai/docs/console/go/) 和 [Model list API](https://opencode.ai/docs/console/api/models)。c20e32a 的按需发现仅覆盖 OpenAI 和 Anthropic。

## 范围和验收
- [ ] 复用 #389 的发现接口和已有协议路由。支持 Go 专属 /inference/go/v1/models，保留已提供的类型、工具、上下文和 reasoning 元数据，未知字段保持未知。
- [ ] 通过公开配置完成至少一种受支持的文本对话协议，含流式回复、工具调用、工具结果回传及续答。可调用兼容的目录外 ID，无需添加静态条目。未支持的协议有明确结果。
- [ ] 允许调用方按官方说明标识自己的客户端和稳定会话（User-Agent、x-opencode-session），同一会话连续请求保持一致，并发会话互不串用，凭据与目标地址隔离。
- [ ] 本地 fixture 校验列表与推理的实际 URL、模型 ID、请求头、工具循环、401/429 和错误脱敏。提供 Rust 示例和真实服务验证状态，注明所测协议与限制。

优先公开现有可组合能力。若已有等价路径，给出可运行示例和测试即可。订阅资格、模型筛选和预算留在 SDK 外。

