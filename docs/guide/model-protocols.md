# Rust 模型发现与协议选择

## 已知自部署端点，直接绑定

宿主已确认网关使用 Responses 或 Messages 协议，且持有原始模型 ID 时，可以直接调用 `bind_explicit`。构造时只做本地校验，无需模型列表或内置供应商前缀。若需要从列表选择协议、预检预算与能力，见[下节](#根据模型列表选择协议)。

下例为 Rust 2021 和稳定版 0.9.0。两个依赖需一同升级。隔离端点返回的 HTTP 错误、超时及流失败可通过[失败诊断](host-diagnostics.md#失败诊断与恢复)区分。

```toml
[dependencies]
orchest = "=0.9.0"
orchest-provider = { version = "=0.9.0", features = ["llm"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

设置 `GATEWAY_API_KEY`，将示例根地址和模型 ID 换成网关的实际值。下例只接纳正常结束的非空文本。

```rust
use orchest::{
    model::StopReason,
    run::{AgentConfig, AgentRun, RunOutcome},
    tool::registry::ToolRegistry,
};
use orchest_provider::routing::{bind_explicit, Api};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let key = std::env::var("GATEWAY_API_KEY")?;
    let model = bind_explicit(Api::Messages, "https://gateway.example/team/v1", &key, "vendor/team/model")?;
    let config = AgentConfig::new("assistant", Default::default());
    let (handle, mut events) = AgentRun::start(
        config, "Reply briefly.".into(), std::sync::Arc::from(model), ToolRegistry::new(),
    );
    while events.recv().await.is_some() {}
    let outcome = handle.outcome()?;
    handle.wait().await;
    match outcome {
        RunOutcome::Completed { output, stop_reason: StopReason::EndTurn } => {
            let text = output.as_str().filter(|t| !t.trim().is_empty()).ok_or("empty or non-text")?;
            println!("{text}");
        }
        RunOutcome::Completed { stop_reason, .. } => return Err(format!("Incomplete: {stop_reason:?}").into()),
        RunOutcome::Failed { .. } => return Err("run failed".into()),
        _ => return Err("no complete answer".into()),
    }
    Ok(())
}
```

- 宿主负责校验地址是否可信、管理凭据、选择协议和版本路径。传入 API 根地址，保留租户前缀与服务要求的版本段，去掉查询参数、片段和推理后缀。SDK 按协议追加 `/messages` 或 `/responses`。模型 ID 中的斜线会原样保留。
- 此入口只支持 `Api::Messages` 和 `Api::Responses`。流式输出与工具调用属于假定能力，绑定成功不能证明服务可用，也不提供已核实的定价、上下文上限或推理能力。宿主应按网关约定设置预算并核验[根结果](run-completion.md)。

### 按部署声明推理档位（Rust，未发布）

使用本分支的工作区依赖。已知网关支持哪些档位时，可替换上例的模型与配置构造。各个绑定独立声明，无需模型列表。

```rust
use orchest::model::ThinkingLevel;
use orchest_provider::routing::bind_explicit_with_reasoning;

let model = bind_explicit_with_reasoning(
    Api::Messages, "https://gateway.example/team/v1", &key, "vendor/team/model",
    [ThinkingLevel::Disabled, ThinkingLevel::High],
)?;
let mut config = AgentConfig::new("assistant", Default::default());
config.model.options.thinking = ThinkingLevel::High;
```

| 每次请求的 thinking | Messages | Responses |
|---|---|---|
| Off | 省略 | 省略 |
| Disabled | `thinking.type=disabled` | `reasoning.effort=none` |
| High | `thinking.type=enabled` 和 `output_config.effort=high` | `reasoning.effort=high` |

仅对使用表中格式的端点启用。Off 始终可选，省略时服务仍可能推理。默认请求为 Medium，声明了 Medium 就会发送。未声明的档位（含 Disabled）在 Coerce 下省略，必须保证发送时请设置 `compatibility_policy` 为 Strict，未声明时会在发请求前失败。原有 `bind_explicit` 仍拒绝 High。

直接调用适配器成功后，查看 `ModelResponse.option_adjustments` 中的 `reasoning_wire`。其中 `requested` 为请求档位，`applied` 为发送的推理字段，空对象表示省略。原因分别为 `provider_default`、`deployment_declared` 或 `undeclared_effort_omitted`。这些信息无法证明服务实际使用的强度。

## 根据模型列表选择协议

从 0.3.0 起，使用 `orchest-provider` 的 `llm` feature 和同版本的
`orchest-protocol`。按凭据和服务根地址各建一个 Deployment，每次运行单独预检。
以下代码放在返回 `Result<(), Box<dyn std::error::Error>>` 的异步函数中。

```rust
use orchest_provider::routing::{Api, Deployment, Requirements};
use orchest_protocol::ThinkingLevel;

let key = std::env::var("OPENCODE_API_KEY")?;
let go = Deployment::new("opencode-go", &key)?;
let mut listing = go.discovery()?;
let id = "gpt-6-luna";
let page = loop {
    let page = listing.next_page().await?.ok_or("model not listed")?;
    if page.models.iter().any(|m| m.id == id) { break page; }
};
let routes = go.routes(Some(&page), id)?;
println!("{:?} {:?}", routes.recommended(), routes.available());
let req = Requirements {
    tools: true,
    effort: Some(ThinkingLevel::Medium),
    ..Default::default()
};
let plan = routes.preflight(&req)?;
println!("{:?} {:?}", plan.route().api, plan.wire());
let options = plan.options();
let model = plan.bind(Some(("my-client/1", "conversation-42")))?;

// 调用方要求 Responses 时单独预检，失败时直接返回错误。
let explicit = routes.preflight(&Requirements { api: Some(Api::Responses), ..req })?;
```

- 原样传入列表中的模型 ID，包括斜杠。列表保留原始 `api` 和 `recommended_api`。
  可用路由只包含 SDK 和当前部署共同支持的协议。每条路由单独列出输入模态、工具、
  流式、精确推理档位及上下文、输入和输出上限。调用方自行筛模型和控制预算。
- 自动选择先检查每条路由能否满足全部要求，再优先选兼容的推荐项。推荐缺失、
  未知或不兼容时依次选 Responses、Messages、Chat。明确指定协议时只检查该项。
  预检不发请求。无匹配项时返回原因，不跨服务回退。
- 默认请求流式文本。三种适配器内部都使用流式传输，调用方可省略事件接收端。
  路由的显式能力覆盖模型通用能力。缺少流式或模态声明时按协议基础能力支持流式文本，
  工具、图片和精确推理档位需要额外依据。
- `effort: None` 使用 SDK 默认 Medium，`Some(ThinkingLevel::Off)` 省略推理选项，
  `Disabled` 明确关闭，其他档位必须精确匹配。用 `requested()`、`options()` 和
  `wire()` 分别查看原始要求、运行参数和实际发送的推理选项。
- 设置 `config.model.options = options`，调用
  `AgentRun::start(config, input, std::sync::Arc::from(model), registry)`。工具续接和重试始终复用该实例。
  保留响应中的完整助手消息和工具调用 ID。Go 的 User-Agent 和会话 ID 由应用提供，
  每个会话使用独立稳定的 ID。新列表仅用于后续运行。
- `with_base_url` 只接收应用信任的服务根地址，例如 Go 的
  `https://opencode.ai/inference/go`。凭据用于该根地址下的 `/v1/models` 和预设推理路径。
  Go 的 Chat 与 Responses 使用 `/openai/v1`，Messages 使用 `/anthropic/v1`。
  忽略发现数据中的地址，禁止重定向。不同 Deployment 的列表不可混用。

## 工具调用返回后，模型请求失败了怎么办

保留本次绑定的适配器和 `plan.options()`。Rust 的 `AgentConfig` 默认没有模型重试策略。需要重试时，在启动前设置 `config.retry_policy = Some(orchest::run::RetryPolicy::recommended())`，并结合任务预算检查次数和退避。运行时遇到可重试错误时，会带着已经记录的工具结果重新请求模型。收到 `ModelRetry` 后撤回上一次尝试的临时预览，按[根运行结果](run-completion.md)判断最终输出。

模型续接失败时，先核对工具是否已产生外部效果。整项任务从头重跑可能造成重复执行。[回环示例](../../examples/sdk-maturity/README.md#provider-选路与工具续接)对照了三种协议在工具执行后发生 503、断流和 400 时的行为。

## 从 RC2 迁移

已有 Go Chat 构造器和 [OpenAI 显式路由](openai-streaming.md) 继续可用。
需要自动选协议时改用上面的发现流程。旧列表需用当前 Deployment 重新获取。
缺少 API 元数据时，只有官方 OpenAI 已验证的模型可用本地能力表，
例如 `Deployment::new("openai", &key)?.routes(None, "gpt-6-luna")?`。
直接服务绑定时传 `None`。自定义根地址不继承官方能力表。其他未知模型返回
`unknown_capability`，可继续使用已有显式构造器。

## 验收

设置对应服务的凭据后按需执行。每项使用两次真实推理请求。

```sh
cargo test -p orchest-provider --features llm --test model_protocols live_go_luna -- --ignored
cargo test -p orchest-provider --features llm --test model_protocols live_openai_luna -- --ignored
```
