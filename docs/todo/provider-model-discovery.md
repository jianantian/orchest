# Provider 模型发现与更新设计

新模型沿用已支持的 API 协议时，调用方拿到模型 ID 就可以试用。应用需要列模型时，可以显式读取配置中的 provider。只有有证据的模型能力才参与自动选型。真正改变请求、流事件或任务生命周期的协议升级仍由 adapter 实现。

## Provider 路由、发现结果和模型能力

| 数据 | 归谁维护 | 用来做什么 |
|---|---|---|
| Provider 路由 | 各 weight-tier adapter | 决定认证、endpoint、请求字段、事件解析和任务生命周期 |
| 发现结果 | 该路由的官方列表接口或调用方部署配置 | 列出模型 ID，说明列表的权限范围和来源 |
| 模型能力 | 官方结构化 model info、已审核的本地目录、调用方对该部署的覆盖 | 决定能力过滤、请求前校验、上下文和费用估算 |

`max_completion_tokens` 是 OpenAI Chat Completions 的请求字段。SDK 的 `max_tokens` 仍表示输出预算。请求编码由 provider profile 决定。网关按自己的协议编码。模型可以改变 reasoning effort 的可选值，这类有证据的逐模型差异属于能力数据。[OpenAI Chat Completions](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create)

## 调用与发现

- **应用已知 ID。** Rust、Python 和 Node 的显式 Chat 构造继续复用 `create_adapter_from_config`。provider 路由匹配后即可发送基础请求。保留完整 wire ID，例如 `openrouter/anthropic/...` 和 `fireworks/accounts/.../models/...`。由上游确认该 ID 对当前部署可用。调用前使用已知能力验证显式要求。未知能力允许基础请求，严格的能力要求由调用方提供已确认的覆盖或收到结构化错误。
- **应用需要列表。** 在 `orchest-provider` 提供一个显式异步发现入口，输入复用 provider 配置的身份、URL 和凭据解析，凭据和 URL 必须来自同一次解析。HTTP、stream、visual 层提供各自的列表请求与解析。一次请求只查一个配置的路由，必要时跟进分页。发现失败返回 provider 错误。没有兼容列表接口的路由返回明确的 unsupported。应用可在界面显示离线目录，并标明来源。
- **应用需要自动选型。** 现有 `list_models`、`find_model` 和 `Registry` 查询继续使用可复现的离线目录。在线发现作为单独调用，供调用方按需消费。后续允许调用方显式把带能力的结果注册到自己的 Registry。未明确声明的能力不满足过滤条件，默认模型也由应用或本地目录明确指定。

### 返回的数据

先定义独立的拥有型发现结果，避免把在线数据装进现有的 `&'static ModelRecord`。结果带 provider、路由适用范围、列表来源和时间，条目带原始模型 ID、可选显示名、停用日期和可选能力字段。列表范围至少区分服务公开目录与当前配置可见的目录。公开名单本身无法确认账号权限、私有部署或每条路由的调用资格。

能力字段支持未知值。价格须附带币种、计量单位及适用路由。上下文、输出上限、工具、模态和 reasoning 只采用该路由明确提供的字段。覆盖按路由和模型 ID 匹配，优先级为调用方显式覆盖、适用的官方结构化数据、已审核本地记录。缺失字段可以从同一路由的低优先级记录补齐。冲突以高优先级的已知字段为准。未知价格不进入费用估算，未知上下文不触发基于猜测的硬截断。

### 各 provider 怎么接入

| Provider | 发现来源与处理 |
|---|---|
| OpenAI | 官方 `GET /v1/models` 提供 ID 和基础信息。列表包含多种 API 的模型。Chat、Realtime 和图像能力需独立证据，价格与能力可用已审记录或部署覆盖补充。[Models API](https://developers.openai.com/api/reference/resources/models/methods/list) |
| Anthropic | 使用官方 Models API。处理分页并映射明确返回的能力和输入输出限制。价格仍来自对应的计价资料。[Claude Models API](https://platform.claude.com/docs/en/api/models/list) |
| DeepSeek | 使用官方 Models API 的按协议能力、推理等级和限制。保留已审核的别名、价格和生命周期信息。[DeepSeek Models API](https://api-docs.deepseek.com/api/list-models/) |
| OpenRouter、Vercel、Elss | 使用网关自己的列表和网关模型 ID。只映射该网关文档定义的字段。OpenRouter 支持的参数、限额或价格不能直接套用到同名的直连模型。Elss 需保留现有的 Chat 和 Messages 路由区分。[OpenRouter Models API](https://openrouter.ai/docs/api/api-reference/models/get-models) · [Vercel 列表用法](https://github.com/vercel-labs/open-agents/blob/main/.agents/skills/ai-sdk/references/ai-gateway.md) · [Elss API 参考](../external/elss/api-reference.md) |
| Fireworks、Volcengine Ark、MiniMax | 先支持已知模型或部署的显式选择。分别校验各自的模型、账户或部署列表与实际推理路由。Fireworks 保留完整账户模型 ID。MiniMax 现有 Chat 能力走 Messages adapter，采用该路由的契约。 |
| AssemblyAI、Speechmatics、Deepgram、Soniox、ElevenLabs、阿里云、火山引擎、MiniMax 的语音路由 | 发现结果明确适用的 ASR、TTS 或 Realtime 路由。语音模型与 voice ID 是不同资源。使用该路由已验证的列表，或从现有目录及部署配置获取，保留语音能力校验。 |
| Renderful、CrazyRouter、阿里云和火山引擎的视觉生成路由 | Renderful 已有按生成类型的列表，可先接入。其它路由以已验证列表或部署配置为准。图像、视频的任务输入与轮询仍由 adapter 校验。[Renderful API 参考](../external/renderful/overview.md) |
| Suno、Mureka、MiniMax、阿里云的音乐生成路由 | 沿用现有模型或部署配置。逐个验证公开列表及其与音乐生成 endpoint 的对应关系，再接入动态发现。 |

## 交付顺序

1. **修复现有 OpenAI 路由，包括配置自定义 URL 时的请求。** 用目录外模型验证请求字段和生产调用路径。对各 Chat profile 的请求编码保留独立回归测试。遇到 provider 弃用公告时，验证现有 adapter 所用的协议和 endpoint。
2. **用两种真实列表验证发现接口。** 先接 OpenAI 和 Anthropic，分别覆盖仅有基础模型信息与结构化能力的情况。测试分页、空结果、认证失败和未知字段。对调用方传入的自定义 URL，只有发现实现明确支持该部署路由时才发请求。证明确实需要更多字段后，再接 OpenRouter、DeepSeek 和其余网关。
3. **移除会误判的逐模型猜测。** 先记录现有严格校验、费用计量和上下文截断的行为，再逐条替换默认价格、窗口和能力推断。覆盖未知模型、明确支持、明确不支持三类情况。对 Rust 验证完成后，让 Python 和 Node 复用同一个发现契约。
4. **用 CI 维护离线目录。** 将已有行逐步整理成可审核的数据文件。检查重复 ID、路由和单位。可选的维护检查比较已接入的官方列表，只报告新增、消失及字段变化。审核后再更新静态快照。模型从上游列表消失时保留现有 ADR 的弃用与移除流程。[目录发布策略](../adr/0003-release-policy.md#provider-catalog-data-amended-2026-10-01)

首版把列表刷新交给调用方。SDK 构造、导入和首轮推理无需联网同步目录。后续有实际缓存需求时，由调用方持有快照并按 provider、endpoint 和授权范围隔离。
