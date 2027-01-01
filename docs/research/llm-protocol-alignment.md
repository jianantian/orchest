# Orchest 三种模型协议与官方 API 的对齐评审

基线为 2026-12-19 的 [main 6f549bea](https://github.com/jianantian/orchest/commit/6f549bea)。本次依据官方文档、源代码和既有测试做静态评审，没有新增线上调用。本文是研究记录，未修改发布契约。P0、P1、P2 表示建议次序。

## 结论

以 OpenAI Chat Completions、OpenAI Responses 和 Anthropic Messages 各自的请求与事件定义为准。应用可以共享文本、函数调用、工具结果、终止原因和用量接口。协议内部保留各自的续接数据，路由层根据部署、模型、协议和本次请求的组合做判断。模型能推理、能返回可见摘要、需要回传推理状态是三个独立问题。

| 对齐项 | Chat Completions | Responses | Messages |
| --- | --- | --- | --- |
| 文本流 | 已解析首个 choice 的文本和最终用量，漏读拒答分片 | 已解析文本和拒答，拒答分片目前也走 Text | 已解析文本和常见停止原因，流内 error 处理不足 |
| 函数与结果 | 按 index 拼接参数，以 tool_call_id 关联结果 | 按 output_index 聚合，核对完成快照，以 call_id 续接 | 按内容块收集 JSON，以 tool_use_id 续接，损坏的 JSON 会回退为空对象 |
| 推理 | 精确档位受模型与工具组合限制，第三方 reasoning_content 属于兼容扩展 | 已回传加密项，未请求和解析可见摘要 | 支持 thinking_delta 和签名分片，空文本与 redacted_thinking 回传有缺口 |
| 结构化输出 | 当前仅 Text、JSON Object | 当前仅 Text、JSON Object | 当前拒绝 JsonObject，官方 Schema 输出尚未接入 |
| 远程工具 | 运行时 MCP 转普通函数 | 同左，未接 OpenAI 托管 MCP | 同左，未接 Anthropic MCP Connector |

## P0　避免误执行和丢失续接状态

### 1. 工具参数完整性和终态

[Messages 解码](../../crates/orchest-provider-http/src/messages/response.rs#L148-L170) 对解析失败的参数使用空对象，并允许缺失的 ID 和名称变成空串。[Chat 解码](../../crates/orchest-provider-http/src/sse/mod.rs#L319-L351) 对坏 JSON 报错，但没有完整校验参数对象和 ID。[运行时](../../crates/orchest/src/run/actor.rs#L1986-L2107) 在存在 ToolUse 块时可以进入工具阶段，即便停止原因为 MaxTokens。后续校验可能拒绝调用，但不宜让损坏的输入以合法空对象进入工具阶段。[Anthropic 对细粒度工具流的说明](https://platform.claude.com/docs/en/agents-and-tools/tool-use/fine-grained-tool-streaming) 明确要求客户端处理不完整 JSON。

建议按以下条件验收。

- 合法无参工具使用空对象可成功。非空残缺 JSON、非对象参数、空 ID、重复 ID、缺名和未闭合块均不得触发工具执行。
- 流中途断开、截断、拒答和上游错误时，即使前面已有完整工具块，也不派发本轮未获授权的调用。分别断言本地工具和 MCP 服务端执行次数为零。
- 区分模型请求数与工具执行数。已有 [duo 测试](../../crates/orchest-provider/tests/model_protocols.rs) 验证预检拒绝时零模型请求，此处验证已收到模型响应后零工具执行。

### 2. 推理续接保真

[Claude Thinking](https://platform.claude.com/docs/en/build-with-claude/thinking) 要求按原顺序保留推理块，包括不透明的 redacted_thinking。display 为 omitted 时普通 thinking 块可以只有签名和空字符串。[接收端](../../crates/orchest-provider-http/src/messages/response.rs#L171-L196) 将空文本变为 None，未处理独立的 redacted_thinking 块。[发送端](../../crates/orchest-provider-http/src/messages.rs#L164-L181) 遇到 None 会省略 thinking 字段。建议增加签名分片、空字符串、遮蔽块、多个工具调用和结果的两轮回放，逐项检查类型、顺序和字段。不可将签名或加密内容展示为思考文本。

[OpenAI 无状态推理](https://developers.openai.com/api/docs/guides/reasoning) 支持保留加密推理项，并提醒调用方保留助手消息的 phase。[Responses 输入](../../crates/orchest-provider-http/src/responses/mod.rs#L40-L102) 已有 store=false 路径和工具 ID 校验，但助手消息被重建为角色和文本，[解码](../../crates/orchest-provider-http/src/responses/stream.rs#L24-L76) 也未保留 phase。建议覆盖中间说明、函数调用、结果、最终答案的完整往返。只回传同一部署和协议允许的字段。

### 3. 流式错误与拒答

- [Chat 官方流事件](https://developers.openai.com/api/reference/resources/chat/subresources/completions/streaming-events) 包含 delta.refusal。[现有解析](../../crates/orchest-provider-http/src/sse/mod.rs#L138-L240) 漏读该字段，只有拒答内容且 finish_reason 为 stop 时可能得到空成功。验收应保留拒答内容和类型，区分 content_filter、length 与正常结束。
- [Responses 官方事件](https://developers.openai.com/api/reference/resources/responses/streaming-events) 区分 completed、failed、incomplete 和 error。[现有解析](../../crates/orchest-provider-http/src/responses/stream.rs#L121-L179) 将后三者统一成 stream_error。[路由包装器](../../crates/orchest-provider-http/src/routing/bind.rs) 还会将内部错误改成 inference_failed。建议保留脱敏的错误类别、截断原因、可用用量和重试信息，在公开 bind 路径验证。
- [Messages 官方流事件](https://platform.claude.com/docs/en/build-with-claude/streaming) 包含流内 error。[现有解析](../../crates/orchest-provider-http/src/messages/response.rs#L225-L335) 可能只报告缺少 message_stop。Chat 和 Messages 均对每个网络块分别做有损 UTF-8 转换并按双 LF 切帧。用中文和 emoji 的每个字节切点、CRLF、心跳、未知事件及中途错误做离线回放。成功流仅一个 Done，用量只计一次，失败不能产生成功终态。

## P1　按模型如实声明能力

1. **直连发现。** [Anthropic 模型列表](https://platform.claude.com/docs/en/api/models/list) 使用 capabilities 和模型限制。[新路由](../../crates/orchest-provider-http/src/routing/metadata.rs#L85-L149) 依赖 api 表，缺表时只对已验证的官方 OpenAI 模型兜底。应给官方 Anthropic 部署增加独立映射，在可信的 Messages 端点上逐项读取事实。未知能力不能借用同名模型或代理的数据。保留旧显式构造器。
2. **推理档位。** [GPT-6 Luna](https://developers.openai.com/api/docs/models/gpt-6-luna) 的 Chat 函数调用要求 reasoning_effort 为 none，[当前联合预检](../../crates/orchest-provider-http/src/reasoning.rs#L207-L235) 符合此限制。Responses 是该模型流式工具加 Medium 的首选验收路径。[Claude effort 表](https://platform.claude.com/docs/en/build-with-claude/effort) 中 Opus 和 Sonnet 4.6 支持 max 但不支持 xhigh，[直连 profile](../../crates/orchest-provider-http/src/providers/anthropic/profile.rs#L110-L142) 却统一声明两者。分别验证允许的档位、显式关、字段省略和 SDK 默认值，不以近似值通过精确预检。
3. **可见摘要。** [Responses 事件](https://developers.openai.com/api/reference/resources/responses/streaming-events) 的 response.reasoning_summary_text.delta 可承载摘要。现有请求只设置 effort 和加密回传，未处理 summary 事件。增加显式摘要选项、分片聚合和最终快照去重。关掉展示仍须能续接。Chat 的兼容扩展只在已声明的部署启用。
4. **工具选择和多调用。** [OpenAI 函数调用](https://developers.openai.com/api/docs/guides/function-calling) 和 [Claude 并行调用](https://platform.claude.com/docs/en/agents-and-tools/tool-use/parallel-tool-use) 支持约束一轮的工具选择。区分模型能生成多个调用、调用方能限制数量、运行时能并发执行三件事。[新路由](../../crates/orchest-provider-http/src/routing/bind.rs#L44-L58) 固定声明 parallel_tool_use=false，旧直连 profile 可为 true，[运行时](../../crates/orchest/src/run/actor.rs#L3202-L3240) 另有并发安全策略。用两个不同 ID 的交错参数、反序完成、同轮结果和串行回退验证，Claude 结果在同一 user 消息中排在文本前。
5. **结构化输出。** [OpenAI](https://developers.openai.com/api/docs/guides/structured-outputs) 的 Chat 使用 response_format，Responses 使用 text.format。[Claude](https://platform.claude.com/docs/en/build-with-claude/structured-outputs) 使用 output_config.format。应在 [公共选项](../../crates/orchest-protocol/src/options.rs#L46-L85) 分开表示 JSON Object、JSON Schema、严格函数参数校验。当前 Responses 显式 strict=false。验收包括不支持时预检拒绝、Schema 与 effort 共存、拒答、截断和模型返回不合规范的参数。

## P2　单独评估厂商托管工具

[McpTool 实现 Tool](../../crates/orchest/src/tool/mcp.rs#L520)，三条路由可复用运行时工具系统。先用本地 MCP 服务分别通过三种模拟模型端点跑完整 AgentRun，检查发现、审批、执行、结果 ID、续接、取消和用量。现有路由测试直接调用 ChatModel，无法替代这组端到端验证。

[OpenAI Responses 远程 MCP](https://developers.openai.com/api/docs/guides/tools-connectors-mcp) 和 [Anthropic MCP Connector](https://platform.claude.com/docs/en/agents-and-tools/mcp-connector) 由厂商侧访问工具。若要开放，应单独定义凭据边界、审批、外部执行与审计事件，默认不自动切换执行方。

## 建议实施顺序

先加离线协议样本和工具执行计数，再修复 P0。然后扩展预检和公共选项，最后评估托管工具。回归矩阵至少覆盖直连 OpenAI 两种协议、直连 Anthropic Messages、Go 代理和缺少能力元数据的部署。线上验收只对已确认可用的模型与授权凭据执行，单独记录服务、模型、参数、可观察事件和结果。
