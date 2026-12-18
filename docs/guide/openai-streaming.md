# OpenAI 流式函数与推理（Rust 0.3.0-rc.2）

依赖 `orchest-provider`（开启 `llm`）和 `orchest-protocol`，版本均为 `=0.3.0-rc.2`。使用 `OPENAI_API_KEY`。以下预检只读取配置和内置能力表，无需凭证或网络。

```rust
use orchest_provider::{create_adapter_from_config, reasoning, ProviderRuntimeConfig};
use orchest_protocol::{ModelError, RequestOptions, ThinkingLevel};

fn prepare() -> Result<(), ModelError> {
    let config = ProviderRuntimeConfig {
        model: "openai/responses/gpt-6-luna".into(),
        api_url: Some("https://api.openai.com/v1".into()),
        ..Default::default()
    };
    let requested = Some(ThinkingLevel::High);
    let plan = reasoning::openai_streaming(&config, true, requested)?;
    assert_eq!(plan.wire, reasoning::Wire::Effort("high".into()));
    let options = RequestOptions {
        thinking: plan.requested.unwrap_or_default(),
        ..Default::default()
    };
    let adapter = create_adapter_from_config(config)?;
    // 在异步上下文中调用 adapter.complete(&messages, &tools, &options, Some(tx)).await
    Ok(())
}
```

第二个参数传 `!tools.is_empty()`。第三个参数传 `None` 表示 SDK 默认值 Medium，`Some(Off)` 省略字段并采用服务端默认，`Some(Disabled)` 显式发 `none`。先用 `Some(Disabled)` 查询 `exact_levels`，再用用户实际选择预检。已有 `reasoning::preflight` 只检查 Chat 选项，无法判断工具组合。

| 官方路由 | 函数工具 | 可选精确值 |
| --- | --- | --- |
| `openai/<model>` 或 `openai/chat/<model>` | 无 | Disabled、Low、Medium、High |
| 同上 | 有 | Disabled |
| `openai/responses/<model>` | 有或无 | Disabled、Low、Medium、High、XHigh |

[GPT-6 Luna](https://developers.openai.com/api/docs/models/gpt-6-luna) 是首选验收模型。使用 `gpt-6-luna` 时，Responses 还可选 Max，Chat 带函数时必须显式选择 Disabled，省略字段会被拒绝。

联合预检覆盖 `gpt-6-luna`、 `gpt-5.4-mini`、`gpt-5.4-nano`、`gpt-5.4`、`gpt-5.5`。未知模型或代理没有已验证的组合信息。显式 Responses 只接受这五个模型和官方地址，支持文本与函数。原有 Chat 地址不会自动切换。预检失败时由调用方重新选择路由或选项。

Responses 使用 `store: false`。消费事件时并发读取通道，等待成功返回且停止原因为 `ToolUse` 后执行工具。将完整的 `response.content` 作为 Assistant 消息追加到历史中，保留加密推理条目。对每个 `ToolUse.id` 追加一个同 ID 的 `ToolResult`（Tool 或 User 角色），再传完整历史继续调用。每轮用量取返回值或 Done 事件一次。失败和截断的流不会返回可调度的工具调用。

[公开 API 两轮示例与验证](../../crates/orchest-provider/tests/openai_streaming.rs) 使用真实 API，会产生费用。

```sh
cargo test -p orchest-provider --features llm --test openai_streaming live_responses -- --ignored --nocapture
```
