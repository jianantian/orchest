# 一次运行什么时候算完成

## 先选入口

- 只需一次模型响应，不用工具或交互，使用[单次调用](../../examples/sdk-maturity/README.md#单次结构化调用)。Rust 的 `atomic::complete` 和 Node 的 `complete` 为异步调用，Python 的 `complete` 为同步调用。JSON 对象模式返回字符串，消费方仍需解析并检查业务字段。
- 需要工具、流式预览、运行中输入或审批，使用 Run。若要求按 schema 返回结构化结果，见[一次决策](#一次决策)。
- 需要重启后继续或找回同一运行中的多份回答，在启动时绑定持久 Session。只想回看结果时，使用[只读补读](committed-results.md)，无需恢复执行。

## 读取运行结果

[0.7.0](../releases/0.7.0.md) 支持可选的结构化完成参数。使用 0.6.0 时可沿用普通文本路径，结构校验继续由宿主负责。

| 宿主任务 | 运行中 | 主流结束后 |
|---|---|---|
| 普通任务 | 处理输入、权限与取消 | 读取根结果，检查 EndTurn 和非空文本 |
| 带引用的对话 | 按消息展示可撤回的预览，单独保留工具提供的来源 | 从根结果取最终正文，按宿主权限脱敏、核对引用。不要拼接历次尝试的文本 |
| 只返回数据的决策 | 限制当前可选动作，省去执行工具 | 从根结果取校验通过的对象，核对业务版本和授权，再按业务 ID 去重提交 |

Rust 持续消费主流到 EOF 后取 `handle.outcome()`。Rust 的 `handle.wait().await` 会消费句柄，只等待任务退出。Python 和 Node 读完主流后用 `await run.wait()` 取得根结果。见[运行控制](run-controls.md)和[三场景可执行测试](../../crates/orchest/tests/host_completion.rs)。子运行、消息结束、工具成功都不足以确定根结果。普通文本允许 MaxTokens 作为截断的完成事件，要求完整交付的宿主应拒绝它。

遇到等待审批，保留等待状态，按会话记录继续。取消、失败、缺少根结果时停止交付。已经派发但效果未知的操作先查证。提前停止读取或调用取消无法撤销已发生的外部写入。

已启用持久会话的 [0.8.0](../releases/0.8.0.md) 消费者可在重连后[补读已提交的结果](committed-results.md)。

查看[三端正式包示例](../../examples/sdk-maturity/README.md)，复验截断、取消、断流重试和再次调用。需要实时展示时，参考[可撤回的消息预览](../../examples/message-preview/README.md)。

## 一次决策

下面的片段假定模型和凭证已就绪。用当前业务允许的选项构造 schema。把可信的 schema 交给 SDK，不要执行模型自己给出的规则。

### Rust

```rust
use orchest::{
    model::{ModelAdapter, StopReason},
    run::{AgentConfig, AgentRun, RunOutcome},
    tool::registry::ToolRegistry,
};
use serde_json::{json, Value};
use std::sync::Arc;

async fn classify(model: Arc<dyn ModelAdapter>, input: String) -> Option<Value> {
    let config = AgentConfig::builder("review", model.model_name())
        .system_prompt("Return one JSON object. Use review when uncertain.")
        .max_steps(1)
        .result_schema(json!({
            "type":"object", "required":["action"], "additionalProperties":false,
            "properties":{"action":{"type":"string","enum":["pass","review"]}}
        }))
        .build().ok()?;
    let (handle, mut events) = AgentRun::start(config, input.into(), model, ToolRegistry::new());
    while events.recv().await.is_some() {}
    match handle.outcome() {
        Ok(RunOutcome::Completed { output, stop_reason: StopReason::EndTurn }) => Some(output),
        _ => None,
    }
}
```

只需数据且没有审批或交互工具时可以像上面这样排空主流。真实任务需要处理即时请求，并保留失败或等待的具体原因。使用已有配置时设置 config.runtime.result_schema。只设置生成选项 generation.output_schema 时，Rust 依旧返回文本，调用方负责解析和验证。

### Python

```python
from orchest import Agent

async def classify(model, api_key, prompt, schema):
    agent = Agent(name="review", model=model, api_key=api_key,
                  system_prompt="Return one JSON object. Use review when uncertain.",
                  result_schema=schema)
    async with await agent.start_run(prompt) as run:
        async for _ in run:
            pass
        result = await run.wait()
        if result["type"] == "run_completed" and result["stop_reason"] == "EndTurn":
            return result["output"]
        return None
```

### Node

```js
const { Agent } = require("orchest-sdk");

async function classify(model, apiKey, prompt, schema) {
  const agent = new Agent({
    name: "review", model, apiKey, resultSchema: schema,
    systemPrompt: "Return one JSON object. Use review when uncertain.",
  });
  const run = await agent.startRun(prompt);
  for await (const _ of run) {}
  const result = await run.wait();
  return result.type === "run_completed" && result.stop_reason === "EndTurn"
    ? result.output : null;
}
```

Python 传字典，Node 传普通对象。可采用与 Rust 例子相同的 JSON。按模型能力选择支持的 schema 子集。将业务标识符编码为字符串，避免跨语言数字精度损失。运行前为宿主设置截止时间，超时请求取消，等待终态或转人工核对。不要对提交结果未知的操作自动重试。

## 契约边界

- 提供方可以拒绝生成选项或降级。SDK 对最终文本独立校验，要求 EndTurn、唯一键的 JSON 对象及 schema 匹配。非法 schema、需要外部读取的引用或冲突格式会在模型请求前失败。模型拒答、截断、重复键和不匹配均不提供成功对象。校验错误不回显正文，消息事件仍可能含原文。
- 结构约束只管最终答复。使用真实工具仍要处理授权、审批、执行错误与对账。即使最终对象符合 schema，也应以工具记录核对外部效果。只有一步预算时，执行工具后可能已无第二步可用于答复。重试、重启和额外摘要都可能增加请求数。
- 代理交接延续已有根约束。恢复时再次提供相同配置，使用明确的业务策略版本。已开启持久审批的宿主应在变更策略时重新核验。SQLite 记录可用于检查结果，不能替代宿主的业务提交记录。
- 以 [Rust](../../crates/orchest/tests/structured_completion.rs)、[Python](../../python/tests/test_async_run.py) 和 [Node](../../js/tests/async-run.test.cjs) 的受控模型测试复现成功和失败，无需外部凭证。
