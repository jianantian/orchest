# 固定 SDK 版本时如何换模型

设计草案。应用在已支持的路由上使用新模型时，只改配置。路由指一个 provider 为某项操作提供的调用方式，涵盖认证、请求、事件解析和任务生命周期。SDK 不自动升级模型。交付范围见[实施计划](../iteration/model-routing/plan.md)。

## SDK 用户如何切换

已有方法决定操作。以下片段展示切换后的预期用法，模型名取自应用配置。当前语音绑定仍会拒绝目录外 ID。

```python
stream = await orchest.start_asr_stream(
    provider="aliyun", model=settings.asr_model,
    format="pcm", sample_rate=16_000, on_event=on_event,
)
```

```js
const stream = await sdk.startAsrStream({
  provider: "aliyun", model: settings.asrModel,
  format: "pcm", sampleRate: 16_000,
}, onEvent)
```

Rust 拟沿用 [create_decision](../../crates/orchest-provider/src/decision.rs) 的类型化构造方式。下面是签名草案。普通调用无需创建 Registry、查询列表、选择协议或传递操作字符串。

```rust
let config = ProviderConfig::new("aliyun", model).with_api_key(key);
let asr = create_streaming_asr(&config)?;
let session = asr.start_stream(request).await?;
```

Chat 继续接收现有的 `provider/model` 和显式协议写法。保留网关 ID 中的斜杠。语音入口保留 provider 与 model 配对规则。省略模型沿用原默认值。新建的 Rust 显式构造入口拒绝空白 ID，旧入口保留原有空值语义。需要同时更换部署、voice 或资源的应用一次发布整份配置。旧会话保留原 adapter。

## 一条路由只维护一个工厂

遵循 [ADR-0001](../adr/0001-provider-unification.md)。`orchest-provider` 提供类型化构造入口。各 tier 在现有注册处声明路由，`orchest-provider-core` 只承载共用的内部数据形状。运行时和绑定不维护 provider 分表。

| 内部数据 | 内容 | 生命周期 |
|---|---|---|
| 路由定义 | provider、稳定路由名、支持的操作、协议保证、类型化构造函数 | 编译期，按 feature 裁剪 |
| 目录条目 | 路由引用、模型 ID、默认标记和已核实的模型信息 | 随 SDK 发布 |
| 已解析配置 | 路由、实际模型、部署选项和适用的能力数据 | 构造一次，随 adapter 持有 |

复用 [Factory 和 Entry](../../crates/orchest-provider-core/src/registry.rs) 的类型边界。按能力分别返回 `Box<dyn Asr>`、`Box<dyn Tts>`、`Box<dyn GenTask>` 等。目录工厂沿用原有模型绑定规则，显式入口将调用方 ID 交给同一构造函数。禁止复制 provider 分支或借用第一行目录条目构造未知模型。自定义 Registry 条目仍由原 Registry 查询和实例化。

对显式调用，按能力读取已编译的路由切片。已知模型关联用按 provider 和完整 ID 查询的只读索引。索引随对应能力首次使用初始化，避免构建全量 `Registry::with_builtin()`。每次新建 adapter 解析一次。音频帧、文本增量和轮询不再查表。只共享不可变定义，不共享用户凭据、连接或任务缓存。

## 怎样选路由

1. 按原 API 校验请求，保留省略模型时的默认选择和错误。Chat 先沿用现有协议解析优先级。已显式指定的协议不再询问路由。
2. 按 provider 和操作找已编译路由。已知模型取其适用路由与候选的交集。仅在同一服务范围有明确反证时拒绝错误操作。自定义部署的别名不继承公有服务的限制。
3. 显式路由必须与候选匹配。只剩一个候选就构造。多个候选返回稳定排序的可选名称。Python 和 Node 通过可选的 `route` 参数消歧。Rust 提供同一构造路径的带路由选项版本，不给公开 `ProviderConfig` 新增必填字段。首次出现真实歧义时再公开该参数。
4. 执行前校验能力和部署条件。未知 ID 允许使用协议保证的基础操作。上游拒绝时保留原错误，禁止重试其他模型。

以[阿里云流式目录](../../crates/orchest-provider-stream/src/catalog/asr.rs)为例，两个模型共用 inference 路由。直接查模型会拒绝新 ID，取第一行会在新增路由后静默误选。按路由去重后，结果如下。

| 输入 | 结果 |
|---|---|
| 未传模型 | 保留默认流式模型 |
| 流式入口传已知批量专用模型 | `UnsupportedOperation`，提示使用 transcribe |
| 新 ID，仅有 inference 路由 | 将 ID 写入 run-task 帧 |
| 新 ID，模拟第二条兼容路由 | `NoMatchingProvider`，列出候选，用户指定后只调用该路由 |
| 路由未编译或不存在 | `NoMatchingProvider`，指出操作与已启用候选 |
| 固定选择器不能表达目标模型，或 options 与显式模型冲突 | `InvalidRequest`，指出冲突字段，不建立连接 |
| 严格要求某能力，证据不足 | 沿用该入口的能力错误，指出缺少的能力 |

## 接入一个新模型要改什么

| 上游变化 | 应用或维护者要做的事 | 验收 |
|---|---|---|
| 现有协议接受新的模型 ID | 应用只改 model，不改 SDK、目录或绑定 | 同一制品用两个目录外 ID，检查真实请求和结果 |
| 需要新的资源或 speaker | 应用同时更新已有部署参数 | 检查握手、启动帧和实际资源 |
| 需要自动选型、价格或上下文信息 | 可选地补一份带来源的模型记录，引用现有路由 | 目录可查，构造器数量不变 |
| 新端点、认证、必填参数、事件或结果形状 | 在所属 tier 扩展 adapter，注册对应路由并增加协议 fixture | 既有操作无需在三种语言重复分发 |

每个 adapter 负责声明哪些字段决定实际调用。阿里云 ASR 使用请求体或启动帧中的 model。[火山 ASR](../../crates/orchest-provider-stream/src/asr/volcengine.rs) 当前默认写入 bigmodel，且 options 可覆盖它。先确认协议允许的值。固定字段保持固定，无法映射的 ID 必须拒绝。[火山 TTS](../../crates/orchest-provider-stream/src/tts/volcengine.rs) 用资源头选部署，speaker 独立。[Realtime](../../crates/orchest-provider-stream/src/omni.rs) 同时传 model 和资源头。测试分别核对实际请求、RouteSelected 和计量依据，区分模型、资源和上游回报值。

## 未知模型如何处理能力和费用

模型事实按 provider、路由、部署范围和原始 ID 隔离。部署引用由应用提供，凭据永不进入模型键。自定义 URL 缺少范围证据时只采用协议保证。逐字段优先采用部署覆盖、适用的官方结构化数据、已审本地记录。明确的否定不能被低优先级数据覆盖。模型信息不能开启 adapter 未实现的能力。

部署覆盖由应用在构造时显式传入，按字段合并成该实例的不可变快照。未传覆盖时不加载外部数据。在线发现返回的列表不会自动改写任何快照。

内部能力值区分支持、不支持和未知。现有公开布尔字段保持兼容，只有确认支持才参与严格筛选。未知上下文返回 `None`，用户给出的限制仍生效。保留原始用量和上游实际费用。缺少币种、单位或适用价格时不估价。

当前 [OpenAI profile](../../crates/orchest-provider-http/src/providers/openai/mod.rs) 对未知模型回填上下文和价格。[运行时](../../crates/orchest/src/run/actor.rs) 会按回填值提前拒绝请求。[BudgetGuard](../../crates/orchest/src/budget.rs) 跳过未知费用。移除猜测值时保持现有预算语义，明确提示费用上限只能约束已知费用。不得把未知费用显示为免费。要求硬性美元限额的应用需提供可信价格或在启动前拒绝未知定价模型。改变默认预算策略需另行评审。

## 生成任务与配置切换

Rust 调用方保留提交时的 adapter。同步图片依赖实例缓存，取回后由应用持久化。支持恢复的异步任务需另存上游任务 ID、路由、模型和版本化部署引用，重启后从原部署查询。单独的 [GenHandle](../../crates/orchest-protocol/src/capability.rs) 不能重建部署。恢复只允许 poll 和 fetch，禁止重复 submit。

Python 和 Node 首期只提供进程内可等待的生成调用。取消等待或超时不保证上游已取消。跨进程恢复需要另行设计可持久化的任务入口。切换与回滚均只影响新操作。

## 接口兼容与发布

新增 Rust 构造函数沿用现有能力 trait 和错误类型。保留 Registry、公开结构体字面量与原有 feature 边界。绑定仅负责参数和错误映射。语音未知 ID 以前在本地失败，今后可能到达上游并计费。升级指南需给出用本地目录预检的示例，便于要求白名单的应用保留原有限制。

## 在线发现独立交付

- **按需发现。** 在 `orchest-provider` 提供显式异步入口，一次只查一个已配置的 provider 路由。列表和调用复用该路由的 URL 与凭据解析。按需处理分页和错误。没有列表接口的路由仍可走显式调用。
- **自动选型。** 现有 `list_models`、`find_model` 和 `Registry` 查询继续使用可复现的离线目录。应用可按需读取在线列表。需要让在线结果参与能力筛选时，应用明确注册有能力证据的条目。未知能力不会满足筛选条件。

### 返回的数据

先定义独立的拥有型发现结果，避免把在线数据装进现有的 `&'static ModelRecord`。结果带 provider、路由适用范围、列表来源和时间，条目带原始模型 ID、可选显示名、停用日期和可选能力字段。列表范围至少区分服务公开目录与当前配置可见的目录。公开名单本身无法确认账号权限、私有部署或每条路由的调用资格。

### 各 provider 的候选来源

下表沿用初稿的调研线索。实施 008 时逐项复核文档和实际响应，验收前不承诺接口覆盖。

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
