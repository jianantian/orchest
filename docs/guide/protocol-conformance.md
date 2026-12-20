# 三种生成协议 · 0.3.0-rc.4

先按[模型发现与协议选择](model-protocols.md)确认部署、模型和当前请求可以共用一条路由。下表说明 Rust 适配器如何编码请求。具体模型接受哪些字段，由部署和服务端决定。RC4 沿用现有目录和选路优先级。

| 行为 | [Chat Completions](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create) | [Responses](https://developers.openai.com/api/reference/resources/responses/methods/create) | [Messages](https://platform.claude.com/docs/en/api/http/messages) |
| --- | --- | --- | --- |
| 流结束 | `[DONE]`，结算空 choices 的 usage | `response.completed`，区分 failed 和 incomplete | `message_stop`，合并输入和输出用量 |
| 函数调用与回传 | `tool_calls[].id` → `tool_call_id` | `call_id` → `function_call_output.call_id` | `tool_use.id` → `tool_result.tool_use_id` |
| 强制调用任意函数 | `required` | `required` | `any`，开启思考时拒绝强制选择 |
| 并行调用 | `parallel_tool_calls` | `parallel_tool_calls` | `tool_choice.disable_parallel_tool_use` 取反 |
| JSON Schema | `response_format.json_schema` | `text.format` | `output_config.format` |
| 思考续接 | 兼容服务的扩展字段按配置启用 | 保留摘要、加密内容和助手消息 phase | 按顺序保留签名、空 thinking 和 redacted_thinking |
| 自定义停止串 | 最多四个 | 本地拒绝 | `stop_sequences` |

## 在已选路的请求中使用

```rust
use orchest_protocol::{GenerationOptions, ToolChoice};

let mut options = plan.options();
options.generation = Some(Box::new(GenerationOptions {
    tool_choice: Some(ToolChoice::Auto),
    parallel_tool_calls: Some(false),
    ..Default::default()
}));
```

将 options 交给有工具定义的请求。设置对每次生成生效，强制调用可能让后续轮次继续请求工具。并行选项只控制模型能否一次返回多个调用。工具执行仍由运行时调度和审批，MCP 工具也走相同流程。只有整轮校验通过，AgentRun 才会派发工具。不要根据参数分片或 `ToolUseEnd` 自行执行工具。流中断、参数损坏、调用 ID 重复、停止原因冲突或拒答与工具调用并存时，本轮失败。Responses 函数项结束事件与最终快照中如有显式状态，均须为 `completed`。

AgentRun 在审批前逐个核对本轮调用的名称、ID 和参数。关闭工具调用、指定名称或禁止并行时，违反请求约束的整批调用都会失败。必选工具的约束对下一轮仍然生效。单个未知或未开放的工具沿用可恢复的工具错误，混合批次中出现这类工具会阻止整批执行。

本地工具和 MCP 工具都按注册的 JSON Schema 校验对象参数。沿用 `null` 表示未声明 schema 的约定，此时仍要求参数为对象。支持文档内引用，禁止读取外部文件或联网解析引用。重复键、缺少必填字段、类型错误和无法编译的 schema 都会阻止执行。钩子改写的参数在该次审批前再次校验。工具一旦执行，后续钩子拒绝或运行错误不会回滚已经发生的副作用。

`strict_tools` 控制函数参数，`output_schema` 控制最终输出。服务端校验具体 schema 支持范围。无法映射的选项组合会在发送前报 `unsupported_option`。Responses 的 `reasoning_summary` 需要开启 `include_thinking` 并允许思考。保留完整助手历史以便下一轮回传，不要只取展示文本。参见 [OpenAI 工具调用](https://developers.openai.com/api/docs/guides/function-calling)和 [Anthropic 思考机制](https://platform.claude.com/docs/en/build-with-claude/thinking)。

### ELSS Messages 的思考选项

在 `elss/messages/<model>` 上，默认的 Medium 发送 `thinking.type=adaptive` 和 `output_config.effort=medium`，保留调用方设置的输出上限。显式设置 `thinking_budget_tokens` 会改用固定预算模式，需确认服务端接受该模式。设置 `ThinkingLevel::Off` 关闭思考。SDK 不根据模型名称猜测支持情况，服务端拒绝时不会自动换模式重试。

## 原生 JSON 与 SSE

需要使用厂商特有的多模态内容、托管工具、续接参数或事件时，可显式选择部署提供的生成端点。以下示例使用已有的部署和模型 ID。

```rust
use orchest_provider::routing::Api;
use serde_json::json;
use tokio::sync::mpsc;

let client = deployment.native(Api::Responses, None)?;
let body = json!({"model": model_id, "input": "Hello", "store": false});
let (tx, mut rx) = mpsc::channel(16);
let (result, ()) = tokio::join!(client.stream(body, tx), async {
    while let Some(frame) = rx.recv().await {
        // 按需处理 frame.event 和 frame.data，避免记录敏感原文。
        drop(frame);
    }
});
result?;
```

非流式请求使用 `client.complete(body).await?`。客户端设置 stream 字段，若显式提供则须匹配。流式请求须并发读取通道，丢弃接收端可取消。原生接口保留未知 JSON 字段和事件，消费 Chat 的结束标记。调用方仍须检查返回状态和业务终态。

原生接口只复用部署的地址和认证，不执行模型预检或 AgentRun 审批。仅传入可信的请求体，厂商托管工具、远程 MCP、存储和授权均由调用方管理。Messages 可用 `with_anthropic_beta` 显式选择 beta。范围限于三个 HTTP 生成端点，不含批处理、文件管理或实时音频连接。

## 迁移和验收

Rust 完整构造 `RequestOptions` 时补上 `generation: None` 或使用 `..Default::default()`，穷举内容块时处理 `ContentBlock::AssistantPhase`。旧序列化请求可省略新字段。Python 和 Node 共享解析及运行时修复，新增类型化选项和原生接口目前仅在 Rust 暴露。

本地运行 `cargo test -p orchest-provider --features llm --test model_protocols` 和 `cargo test -p orchest --test protocol_mcp`。前者检查字段、事件、逆序结果和错误，后者通过本地 HTTP 驱动真实 AgentRun，分别统计进程内工具和 MCP 工具的执行次数，同时检查异常流未触发审批或下一轮请求。CI 还运行 `bash scripts/protocol-audit/run.sh`，通过回环服务向真实 AgentRun 注入 210 组流，每组分别走进程内工具和 MCP。失败样本必须只有一次模型请求，且没有权限决策、审批、派发或副作用。成功样本检查两轮请求、结果关联 ID 和最终输出。在线验收单独记录模型和端点，只代表该部署当次结果。
