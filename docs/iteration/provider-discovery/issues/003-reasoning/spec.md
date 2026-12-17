## 场景
Rust 调用方需要在请求前知道某个 provider、模型和协议组合可准确使用哪些思考等级，并能判断发出请求时是否发生了转换。c20e32a 中已有 ThinkingLevel、ReasoningCapability 和选项兼容机制。以 DeepSeek 为例，profile 将 Medium 映射到 high，Minimal 到 low，XHigh 到 max。仅检查 thinking 布尔值会给出错误选项。

## 范围和验收
- [ ] 复用现有能力和选项解析接口，区分可精确设置的等级、关闭、固定行为和信息未知。说明 SDK 默认值与省略上游参数的区别。目录外 ID 不应仅凭名称获得未经证实的等级。
- [ ] 提供公开途径在请求前拒绝无法精确表达的显式等级，或在发送前明确报告映射结果，调用方可据此停止。保留现有兼容模式可用性。
- [ ] Rust 示例通过 AgentConfig / RequestOptions 设置等级，验证流式和带工具的多步请求实际发出的字段。区分请求值、SDK 发出值和供应商未披露的内部行为。
- [ ] 用本地协议 fixture 覆盖 OpenAI、DeepSeek 和可用的兼容路由，含默认、关闭、合法值、不可精确表达值及未知能力。核实 [DeepSeek effort 映射](https://api-docs.deepseek.com/guides/thinking_mode)。若已有公开能力可满足某项，补示例和回归测试即可。

不要求 SDK 维护产品偏好、跨供应商统一档位或输出模型内部推理。

