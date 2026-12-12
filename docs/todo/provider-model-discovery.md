# Provider 模型发现与更新设计

**目标是固定 SDK 版本，只改应用的模型配置，就能将已有能力切到同一路由上的新模型。** 这条保证覆盖 Chat、批量和流式 ASR、TTS、Realtime、图片、视频和音乐。新模型复用的路由须已能处理它所需的认证、输入、响应、事件和任务生命周期。新增 API、必填字段、事件格式或媒体结果类型属于 adapter 升级。

语音的目录依赖和生成接口的覆盖范围需要一次 SDK 更新才能补齐。此后，同一条已支持路由上的模型换代按配置发布。

## 当前实现检查

| 能力 | 固定当前 SDK 能做到什么 |
|---|---|
| Chat | `create_adapter_from_config` 已能用目录外 ID 构造 adapter。内置 Registry 的按 ID 查询仍要求静态条目。[构造入口](../../crates/orchest-provider-http/src/lib.rs) |
| 批量和流式 ASR | Python 和 Node 的共享选择器在发请求前拒绝目录外 ID。HTTP 和 WebSocket 的目录工厂还会把配置里的 ID 改成条目 ID。[共享选择器](../../crates/orchest/src/bindings/asr.rs) · [HTTP 工厂](../../crates/orchest-provider-http/src/lib.rs) · [WebSocket 工厂](../../crates/orchest-provider-stream/src/lib.rs) |
| TTS 和 Realtime | TTS 的一次合成、音频流和双工 API 共用目录选择器。Rust 的 TTS 和 Realtime 工厂可以在选中已有路由后接受不同的配置 ID，但按新 ID 查询仍会失败。火山引擎部分语音路由还需要单独的资源 ID 和 speaker。[TTS 选择器](../../crates/orchest-provider/src/tts.rs) · [语音工厂](../../crates/orchest-provider-stream/src/lib.rs) · [火山引擎 TTS](../../crates/orchest-provider-stream/src/tts/volcengine.rs) |
| 图片、视频和音乐 | Rust 的 GenTask 工厂能接收配置 ID。先按 provider 和输出类型定位现有路由，再传新 ID。火山引擎图片和视频是两个 endpoint。当前 Python 和 Node 包还没有原生 GenTask 生成入口。[视觉工厂](../../crates/orchest-provider-visual/src/lib.rs) · [音乐工厂](../../crates/orchest-provider-http/src/lib.rs) |
| 新媒体路由 | 当前 Renderful adapter 返回图片资产。列表接口能列出视频模型也不能证明这个 adapter 会正确处理视频。支持新输出类型时需验证返回的媒体类型和资产角色。[Renderful adapter](../../crates/orchest-provider-visual/src/gen/renderful.rs) |

本地模拟服务用同一个 Rust 二进制依次接收两组目录外 ID。按 provider 与输出类型构造的火山引擎图片和视频请求都带上了原始 ID，并发到各自的 endpoint。按 ID 查询 GenTask、流式 ASR 选择及 TTS 双工入口返回了 `NoMatchingProvider`。另一组探针确认 MiniMax 音乐请求也透传原始 ID。同步图片任务只在提交它的 adapter 实例上还能取回，切换到新实例查询同一 handle 会失败。这些探针验证本地请求、选择和缓存行为，上游模型权限及媒体结果由后续联调验证。

## Provider 路由、发现结果和模型能力

| 数据 | 归谁维护 | 用来做什么 |
|---|---|---|
| Provider 路由 | 各 weight-tier adapter | 决定认证、endpoint、请求字段、事件解析和任务生命周期 |
| 发现结果 | 该路由的官方列表接口或调用方部署配置 | 列出模型 ID，说明列表的权限范围和来源 |
| 模型能力 | 官方结构化 model info、已审核的本地目录、调用方对该部署的覆盖 | 决定能力过滤、请求前校验、上下文和费用估算 |

`max_completion_tokens` 是 OpenAI Chat Completions 的请求字段。SDK 的 `max_tokens` 仍表示输出预算。请求编码由 provider profile 决定。网关按自己的协议编码。模型可以改变 reasoning effort 的可选值，这类有证据的逐模型差异属于能力数据。[OpenAI Chat Completions](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create)

## 应用只维护一份模型配置

应用给用途取稳定名字，例如 `voice.reply`、`media.image` 或 `media.video`。每个用途绑定 provider、操作和模型 ID。仅当同一个 provider 对同一操作有多个 SDK 路由时，才额外指定路由。API key 仍从现有 secret 配置解析。TTS 的 voice、Realtime 的部署和资源 ID 保持各自的字段。应用可以沿用已有配置格式。

示例里的模型 ID 来自应用部署配置，可以替换。键名是应用约定，SDK 接收相应操作已有的参数。

```json
{
  "voice.reply": {
    "provider": "aliyun",
    "operation": "tts.duplex",
    "model": "deployment-tts-model",
    "voice": "deployment-voice"
  },
  "media.video": {
    "provider": "volcengine",
    "operation": "generate.video",
    "model": "deployment-video-model"
  }
}
```

正常升级只改 `model`，必要时连同 voice、部署引用或该路由已支持的选项一起发布。由应用在现有配置发布或重载机制中一次性应用新配置。新请求、新语音会话和新生成任务读取新值。进行中的语音会话保持启动时的选择。生成任务从 submit 到 poll、fetch 保留提交时的路由和部署。同步生成当前把结果缓存在 adapter 实例内。重载后让旧实例继续服务已有任务直到取回，或先把结果保存到应用存储。支持重启后恢复的异步任务由应用保存上游任务 ID、路由和部署引用，从原部署恢复查询。应用回滚配置仅影响新的操作。[任务句柄](../../crates/orchest-protocol/src/capability.rs) · [同步生成缓存](../../crates/orchest-provider-core/src/gen.rs)已有会话和任务记录应关联实际使用的模型 ID。SDK 不负责托管配置。

## 调用与发现

- **显式调用。** 在 `orchest-provider` 复用现有 tier 构造器，按 provider 和操作定位路由，再将原样模型 ID 交给 adapter。Chat 可继续用 `create_adapter_from_config`。ASR 区分 batch 和 stream，TTS 区分一次合成、输出流和双工，GenTask 区分 image、video 和 music。批量和流式入口不能仅凭字符串前缀推断路由。Rust 先落地，Python 和 Node 复用相同选择逻辑。未知模型仍可使用路由已保证的基础能力，严格启用模型特性时须有能力证据。
- **按需发现。** 在 `orchest-provider` 提供显式异步入口，一次只查一个已配置的 provider 路由。列表和调用复用该路由的 URL 与凭据解析。按需处理分页和错误。没有列表接口的路由仍可走显式调用。
- **自动选型。** 现有 `list_models`、`find_model` 和 `Registry` 查询继续使用可复现的离线目录。应用可按需读取在线列表。需要让在线结果参与能力筛选时，应用明确注册有能力证据的条目。未知能力不会满足筛选条件。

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

## 交付顺序和验收

1. **先交付固定 SDK 换模型。** 用现有 tier 构造器提供按路由构造的入口。补齐 ASR 路由工厂与模型透传、TTS 和 Realtime 参数选择。为已有 Rust 生成能力明确按 provider 和输出类型构造的入口。需要给 Python、Node 原生提供图片和视频时，随这次基线补齐 GenTask 绑定。
2. **用同一 SDK 制品验收。** 安装一次。用本地 HTTP 和 WebSocket fixture，从正常公开入口依次传入目录外 `model-a` 和 `model-b`，只改变配置。分别断言 Chat、批量和流式 ASR、TTS 一次合成和双工、Realtime、图片、视频、音乐发到了预期 endpoint，且原样发送 ID、voice 和资源引用。检查路由歧义会明确报错，已知不支持的能力也会报错。改变配置后，旧视频任务仍使用提交时的部署完成 poll 和 fetch。旧同步图片的结果可从原实例取回，新任务使用新配置。
3. **增加发现和能力数据。** 先验证 OpenAI 和 Anthropic 两类列表，再接语音或生成中有可靠列表的路由。用结构化能力和显式部署覆盖替换猜出的价格、上下文和模型特性。能力数据更新不再绑定 SDK 发版。
4. **用 CI 维护离线目录。** 校验 ID、路由与计量单位。可选作业报告供应商列表变化，审核后再更新随包快照。SDK 导入、选择和首轮请求无需预先同步目录。[目录发布策略](../adr/0003-release-policy.md#provider-catalog-data-amended-2026-10-01)
