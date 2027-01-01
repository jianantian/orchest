# Orchest 与 Anthropic Managed Agents 的架构差距

2026-12-18 · Orchest [main@c20e32af](https://github.com/jianantian/orchest/tree/c20e32afa0fce1b55c0a17c9fdf5f90e1a5e5c3a) · 对照 Anthropic 2026-04-08 的[架构文章](https://www.anthropic.com/research/managed-agents)及本次查阅的 Managed Agents 产品文档，承接 [Pi 1.8 会话与持久执行分析](orchest-vs-pi-1.8-session-durable.md)。研究建议，未变更 [ADR-0005](../../adr/0005-host-integration-contract.md)、[路线图](../../iteration/roadmap.md)或[发布范围](../../releases/0.3.0.md)。

## 结论

四阶段已经验证，进程退出后，另一进程能从同一份会话记录接管获批工作。Managed Agents 提醒我们再考虑一个问题。**如果接管时原工作区、工具实例或凭据已经变化，继续执行的还是用户批准的那次操作吗？**

优先保留 Pi 分析提出的统一只读工作视图和离线审批说明，并增加两项检查。第一，区分会话可以恢复、资源可以恢复、当前权限允许执行。第二，明确每条执行路径能接触哪些凭据，覆盖工具启动和依赖安装。历史读取可以在现有 SessionStore 与证据能力上增量扩展。现阶段无需引入云端控制面、通用任务调度器或新的工具类型。

| 设计问题 | Pi 对照带来的重点 | Managed Agents 增加的视角 | Orchest 建议 |
| --- | --- | --- | --- |
| 谁在等什么 | 输入边界、任务图、唤醒和重启上限 | 接管者还需要哪些外部资源 | 在同一观察位置列出待办，同时标出外部条件的核验时间 |
| 如何找回遗漏的内容 | 压缩来源、占用有效期 | 按位置回查原始历史，重新组织输入 | 先提供受控、有限的历史读取，按需交给上下文策略 |
| 如何恢复执行 | 中断计数、挂起与检查点 | 循环、工作区和连接可分别失效 | 记录资源身份与恢复依据，区分重连、重建和结果核对 |
| 谁能使用权限 | 审批对象、重派安全 | 凭据保管、出口限制、代理授权 | 绑定实际资源与操作，执行环境只获得必要的能力 |
| 哪些组件可替换 | 会话解释与持久工作分离 | 支持多种 Harness 和执行环境 | 核心保持稳定的执行约束，按模型变化的策略独立评测 |

## 1. 先区分架构、产品和 SDK 的保证

[Anthropic 的设计](https://www.anthropic.com/research/managed-agents)把追加式 Session、调用模型并路由工具的 Harness、执行代码的 Sandbox 分开。推理不必等待容器初始化。文中报告首 Token 延迟中位数约降低 60%，P95 降低超过 90%。这衡量的是其托管环境移除启动等待后的收益，不能外推到本地 SDK 的总耗时。文中的 wake、getEvents、provision 描述架构交互，下文不把它们当作公开 API 签名。

| 组件 | 故障后需要保存什么 | Orchest 当前落点 |
| --- | --- | --- |
| Session | 消息、工作身份、决策、派发与结果的顺序和耐久位置 | [SessionStore](../../../crates/orchest/src/session/store.rs#L104-L176) 与 [SessionLog](../../../crates/orchest/src/session/log.rs)。恢复取决于所选后端与刷盘结果，内存存储无法跨进程保留 |
| Harness | 可重新装配的运行配置、权限依据与待继续位置 | [恢复入口](../../../crates/orchest/src/run/mod.rs#L228-L319)重新装配运行，宿主提供模型、工具、Hook 和配置。[Supervisor](../../../crates/orchest/src/run/supervisor.rs#L235-L262)的进程内重启不能替代外部拉起 |
| 执行环境 | 资源身份、可用版本、持久产物与已发生的外部操作 | [Tool](../../../crates/orchest/src/tool/mod.rs#L44-L87)统一调用，[ScriptExecutor](../../../crates/orchest/src/skill/executor.rs#L42-L61)负责脚本执行。没有覆盖所有工具的资源恢复协议 |
| 凭据与权限 | 当前主体、授权范围、撤销状态和允许访问的目标 | [权限策略](../../../crates/orchest/src/tool/policy.rs)和[执行指纹](../../../crates/orchest/src/session/inspection/description.rs#L141-L151)约束复用。实际凭据保管和资源侧鉴权依赖宿主与工具实现 |

“无状态”指允许替换承载循环的进程。尚未保存的流式输出、内存队列、活动连接和临时文件都有自身寿命。即使循环能从日志重建，也不能假定这些对象随之恢复。Anthropic 的结论允许通用和专用 Harness 并存，[推文](https://x.com/xiaomovps/status/2133431243241132287)关于产品形态最终收敛的判断不作为设计前提。

## 2. 四阶段已经覆盖什么，换一台机器还缺什么

| 交付 | 已验证 | 把原进程和工作区都撤掉后 |
| --- | --- | --- |
| [#398 上下文压缩](../../archive/iteration/context-compaction/verification.md) | 持续引导独立管理，切分保留调用与结果，超窗前预检，失败不应用候选历史 | 摘要中“文件已写入”只能证明历史陈述，不能证明接管后的文件仍存在 |
| [#405 只读检查](../../archive/iteration/session-inspection/verification.md) | 会话实例、观察位置、耐久位置、配置差异和用量可查，旧观察位置可被拒绝 | 身份比较依赖宿主填入的域与版本。相同工具名、路径和版本可能解析到不同资源 |
| [#414 可靠输入](../../archive/iteration/reliable-input/verification.md) | 接收与纳入分离，同 ID 同内容重试去重，失败后保留队列 | 提交身份不能替代外部作业 ID。重复提交更正也不会自动撤销已准备的工具参数 |
| [#423 持久审批](../../archive/iteration/durable-approval/verification.md) | 固定 Hook 后参数，离线决定，接管复核，先落派发标记，结果未知不自动重派 | 授权工作进程还要能读私有参数文件、核对目标、取得可用凭据。只复制 SQLite 文件不足以完成接管 |

[#425 的联合测试](../../archive/iteration/session-recovery-e2e/prd.md)在同一实例中依次验证压缩、等待、接收更正、批准、派发、记录结果、纳入更正、再次压缩。[旅程断言](../../../crates/orchest/tests/approval_recovery/journey.rs#L247-L272)覆盖了更正与审批的顺序。跨语言接管使用共享的会话和参数存储，未模拟丢失工作目录、跨主机存储一致性或凭据轮换。

### 一个能区分三种恢复保证的例子

假设用户批准把补丁写入仓库 A 的相对路径。批准后进程退出，宿主在同一路径挂载仓库 B。工具名称、实现版本和参数字节均相同。

1. [接管检查](../../../crates/orchest/src/run/approval.rs#L93-L120)核对存储范围、会话、实例、观察序号与审批键，能拒绝旧会话或过期位置。
2. [派发前准备](../../../crates/orchest/src/run/approval.rs#L121-L161)复核审批阶段、指纹、预算、工具和参数。如果宿主把仓库身份纳入授权域，域变化已经可以使旧批准失效。
3. 如果宿主只填写一个长期不变的租户标识，[复用判断](../../../crates/orchest/src/session/inspection/description.rs#L141-L151)无法从相同字符串发现挂载变化。即便检查时是 A，写入前仍可能切换到 B。资源持有者还需要在操作时核对目标或使用已绑定的资源句柄。

因此先给宿主一份授权域构造和资源核验范例。若同一会话连接多个独立目标，粗粒度域会使无关审批一起失效，这时再考虑按工具或操作绑定资源。不要把每次容器重启都视为目标变化，也不要把相同路径当作身份证明。

## 3. Session 应支持按需回查，但不能直接把日志交给模型

### 3.1 现有能力比“只能全量重放”更细

- Rust [read 与 read_event](../../../crates/orchest/src/session/store.rs#L149-L171)已经支持从某序号读到末尾和单条读取。默认点查可退回读取整个后缀，[SQLite 有独立点查](../../../crates/orchest/src/session/sqlite.rs#L373-L423)。当前接口没有同时限定终点、条数和字节数的历史页。
- [受保护的只读检查](../../../crates/orchest/src/session/inspection/snapshot.rs#L26-L88)负责一致性与恢复判断。[SQLite 快照](../../../crates/orchest/src/session/sqlite/inspect.rs#L60-L154)读取历史以重建报告。读取一条旧消息不需要重做整份检查，但单条消息也不足以证明工作可安全继续。
- 可选的 [projection_origin](../../../crates/orchest/src/session/evidence/lineage.rs#L26-L100)能追踪普通消息、成组工具结果和替换位置。[来源选择](../../../crates/orchest/src/session/evidence/lineage.rs#L186-L212)对超过 256 个位置的情况跳过映射，Hook 可能改写时允许 Unknown。[绑定层](../../../crates/orchest/src/bindings/session.rs)的尝试元数据分页和[受控输入重建](../../../crates/orchest/src/session/evidence/content.rs)分别解决诊断与取证。它们都不承诺任意历史可完整还原。

这细化了 Pi 分析中的“补充压缩来源”。优先让宿主能从检查结果找到已有证据，明确缺失、过期、未授权或来源不明的情况，避免建立第二份完整消息存储。

### 3.2 本机读取实验

在 macOS arm64 未优化构建上，每个规模新建一个 SQLite 文件，先写 RunStarted，每步写 StepStarted、含 128 个 ASCII 字符的 AssistantMessage、StepEnded，统一刷盘。复用只读连接，各路径预热一次，随后 11 次取中位数。断言点查序号、后缀长度和检查位置。计时含反序列化及返回值释放，不含打开文件和写入。

| 事件数 | 点查第 3 条 | 从第 3 条读到末尾 | 读取末尾 10 条 | 完整检查 |
| ---: | ---: | ---: | ---: | ---: |
| 31 | 0.020 ms | 0.110 ms | 0.049 ms | 0.144 ms |
| 301 | 0.030 ms | 0.984 ms | 0.049 ms | 1.016 ms |
| 3,001 | 0.019 ms | 9.991 ms | 0.055 ms | 10.410 ms |
| 15,001 | 0.020 ms | 51.957 ms | 0.053 ms | 53.969 ms |

如果只想回看第 3 到 12 条，调用 read 后在内存截断仍会支付读取整个后缀的成本。先补有上下界的批量读取，再根据真实负载决定是否做投影缓存。表中没有测量拟议接口、并发写、大工具输出或 Anthropic 服务。

### 3.3 两类读者应有不同权限

| 读者 | 建议返回 | 约束 |
| --- | --- | --- |
| 经授权的宿主 | 绑定存储范围、会话实例、固定截止位置与读取策略版本的历史页，附来源和下一位置 | 后续追加不能改变旧页，实例替换或权限撤销后旧游标失效。限制单条及整页大小，超限给出可解释的省略标记 |
| 模型或上下文策略 | 宿主允许的消息片段及引用，保留调用和结果的关联 | 默认排除私有引导、审批材料、凭据和未授权的工具输出。历史文本作为旧数据处理，不能重新变成系统命令、审批或待执行调用 |

[Compacted 替换投影](../../../crates/orchest/src/session/log.rs#L384-L399)允许重新选择可见内容。若模型需要主动回查，宿主可注册受限的普通只读 Tool，限制会话、条数和 token 预算。无需新增协议，也不应把任意 SessionStore 句柄暴露给模型。

### 3.4 断线恢复要区分实时流与持久事件

[Managed Agents 事件流](https://platform.claude.com/docs/en/managed-agents/events-and-streaming)建议先开流、再拉历史、按事件 ID 去重，并检查历史里还待答复的调用。Orchest 的[次级订阅者](../../../crates/orchest/src/events.rs#L551-L623)可能收到 EventsDropped。实时增量与 SessionEvent 并非逐条对应，不能直接把运行时通知编号当作日志序号。

建议先订阅并暂存通知，再读取一致快照，以持久事实重建待办。只对具备稳定关联的事件去重，无法对应的增量只用于临时展示。发生丢失时重新检查，明确哪些流式文本无法恢复。观察序号领先于耐久位置时显示待确认，禁止据此触发外部操作。

## 4. Harness 的可替换性取决于恢复边界

### 4.1 哪些策略可以换

Anthropic [举过一个模型换代的例子](https://www.anthropic.com/research/managed-agents)。为缓解 Sonnet 4.5 临近窗口上限时过早收尾而加入的上下文重置，换到 Opus 4.5 后成了多余开销。Orchest 可以用同一个原则审查现有压缩逻辑。

| 保持在核心的约束 | 允许随模型或宿主调整的策略 |
| --- | --- |
| [预检](../../../crates/orchest/src/run/actor.rs#L1564-L1640)验证实际候选请求，失败不污染原日志 | 如何估算特定模型的输入成本，何时缩减可选材料 |
| [压缩](../../../crates/orchest/src/run/compaction.rs#L47-L144)保护调用与结果配对、待纳入更正，候选通过校验才提交 | 触发阈值、冷却、保留长度、摘要提示和检索顺序 |
| 接收去重、独占写入、审批约束、派发标记、未知结果处理 | 哪些历史要预取，哪些失败提示用户，何时请求宿主唤醒 |

已有 [Hook](../../../crates/orchest/src/hook/mod.rs#L89-L132)可以调整模型请求、缩减附加内容、参与压缩。建议先在相同历史上比较两种策略，记录请求大小、摘要调用次数、关键信息找回率、总成本和失败原因。只有现有 Hook 不能表达的选择才考虑新接口。更换策略只能提交候选上下文，不能改写执行账本或放宽授权。

### 4.2 谁负责重新启动

Pi 的[调度器](https://github.com/earendil-works/pi/blob/v1.8.0/packages/durable/src/harness/scheduler.ts#L479-L515)能累计中断次数。Anthropic 的架构补充了进程替换后的资源装配。两者结合，适合在现有[能力判断](../../../crates/orchest/src/capabilities.rs#L96-L130)之上区分三步。

1. **纯读取。** 从同一快照给出工作、待办、审批、未知结果、最后确认位置和所需资源。没有访问外部系统时，资源状态保持“未核验”。查询不启动容器、不刷新凭据、不增加重启次数。
2. **宿主准备。** 由宿主找到执行节点、确认工作区和产物、核验权限，给出带时间和有效范围的结果。准备期间其他进程可能已推进日志，不要长期持有写租约等待远程调用。
3. **有条件地继续。** 取得写权后重读，复核位置、期限、资源绑定、预算与中断上限。实际执行端再次验证资源。资源失效、未经确认、达到上限或外部结果未知时，分别说明阻塞原因，不统一退化为重试。

本地日志与远端资源无法靠一次 SQLite 读取获得原子快照。第一步产出持久事实，第二步产出可能过期的外部观察，第三步才决策。这里补充了 Pi 分析中“一次读取”的适用范围。

## 5. 执行环境可以被替换，工作成果需要单独保管

[云端环境文档](https://platform.claude.com/docs/en/managed-agents/environments)区分可复用的环境配置与每个会话自己的沙盒。[空闲恢复说明](https://platform.claude.com/docs/en/managed-agents/events-and-streaming)还区分会话历史与沙盒检查点。按本次查阅的云端规则，沙盒状态自创建起保留 30 天，活动不延长，失效后从新沙盒继续。这个产品期限不应成为 Orchest 默认值。

### 5.1 当前的隔离声明和实际调用路径

[ExecutionBackend](../../../crates/orchest/src/tool/sandbox.rs#L32-L75)只有名称和隔离强度两个方法。[运行配置](../../../crates/orchest/src/run/config.rs#L466-L486)依据宿主声明生成 EnforcementFacts。注入声明本身不会把工具导向容器。内建[读文件](../../../crates/orchest/src/tool/builtin.rs#L135-L151)和[写文件](../../../crates/orchest/src/tool/builtin.rs#L201-L223)直接访问执行进程可见的文件系统。宿主当然可以把整个进程放进受限环境，或只给脚本注入独立执行器，两者覆盖范围不同。

先让宿主能回答每个工具在哪里执行、由谁落实只读限制、能否使用网络和访问宿主目录。保留 Soft、Hard 和未声明的区别。只有脚本位于强隔离环境时，不能据此将同批注册的本地文件工具或外部 MCP 服务都标为强隔离。

### 5.2 建议独立描述四类对象

| 对象 | 最少需要的事实 | 失效后如何处理 |
| --- | --- | --- |
| 环境配置 | 镜像或依赖版本、网络与挂载策略的版本 | 可以重新创建环境，不能声称原文件已恢复 |
| 运行实例 | 当前执行节点、实例代次、关联工作区、可用期限 | 先重连，无法核验时阻止依赖原状态的写操作 |
| 持久产物 | 经授权的外部引用、内容摘要、来源工作、保留期 | 下载后校验，缺失或不匹配时说明缺口，禁止把空目录当作已恢复 |
| 外部操作 | 调用身份、外部作业引用、幂等或核对依据、结果可信度 | 只查询原作业。缺少可靠依据时保留 Unknown，重建环境不重派 |

这些是建议宿主提供的最小信息，具体镜像编排、文件同步和产物保留由宿主负责。先在一个需要工作区的工具中试验惰性初始化。比较纯对话、首次使用工具、复用已有环境和失效重建四条路径，分别记录首 Token、首次工具可执行时间与任务总耗时。工具定义若依赖在线发现，还要单独测量发现开销。

[Anthropic 自托管沙盒](https://platform.claude.com/docs/en/managed-agents/self-hosted-sandboxes)允许客户侧 worker 领取工作并返回工具结果，循环仍由 Anthropic 运行。Orchest 按 [ADR-0005 D3](../../adr/0005-host-integration-contract.md)由远端执行节点内嵌运行时。可以借鉴节点身份、领取工作与失联处理，保留执行侧的权限判断和工作区管理。多个环境也仍通过 Tool 暴露能力，MCP 只承担传输，[Skill 仍承载过程知识](../../polaris/concept-boundaries.md)。

## 6. 凭据边界要覆盖启动、安装、执行和记录

[Managed Agents 安全边界](https://platform.claude.com/docs/en/managed-agents/secure-deployment-risks)将凭据保管和使用授权分开。托管 MCP 凭据留在沙盒外，环境变量凭据可通过占位符和受限目标注入。能发起获授权请求的代码仍可能误用权限。自建工具、MCP 服务及自托管基础设施仍需独立控制。

| Orchest 路径 | 当前源码行为 | 值得补的约束 |
| --- | --- | --- |
| [脚本执行器](../../../crates/orchest/src/skill/executor.rs#L79-L103)与[能力声明](../../../crates/orchest/src/skill/env_manager.rs#L12-L26) | 裸子进程清空环境后填入调用者提供的字段。声明的变量名可用于读取宿主环境 | 宿主授权清单与请求清单取交集。声明不能自行授予访问秘密的权限 |
| [代码执行工具](../../../crates/orchest/src/tool/code_exec.rs#L288-L297) | 传入 PATH 和 HOME。环境变量精简不限制可读文件或网络 | 针对不可信代码使用独立目录、受限挂载和网络策略，在实际执行环境验证 |
| [Skill 环境准备](../../../crates/orchest/src/skill/env_manager.rs#L149-L225) | 创建 venv、安装 Python 或 Node 依赖时直接启动命令，这些启动点未使用脚本执行器的环境清理 | 单独定义安装阶段的环境与软件源权限。安装凭据不延续到脚本执行 |
| [MCP stdio](../../../crates/orchest/src/tool/mcp.rs#L119-L133) | 直接启动服务进程，未显式清空父环境 | 明确服务信任级别与允许继承的字段，兼容已有服务所需的 PATH 等配置 |
| [MCP HTTP 配置](../../../crates/orchest/src/tool/mcp.rs#L22-L39)与[请求](../../../crates/orchest/src/tool/mcp.rs#L397-L410) | 可在进程内持有 Bearer 字符串。配置派生 Debug 和序列化，调用方应避免原样输出 | 增加脱敏测试与按目标解析凭据的可选入口。代理限定服务、主体、操作和有效期，长期秘密留在可信侧 |
| [持久审批参数](../../../crates/orchest/src/session/approval/options.rs#L10-L79)与[证据内容](../../../crates/orchest/src/session/evidence/content.rs) | 私有目录中的参数 JSON 有摘要校验，证据内容另有采集策略 | 明确文件访问者、保留与清理方式，隔离执行目录。检查证据脱敏时还要检查原日志、工具结果和调试输出 |

上表是代码路径和信任前提的比较。未发现实际部署中秘密已被读取的证据，也未测试任何生产凭据。优先用合成标记做回归，分别验证启动、安装、工具执行、错误和报告。改变现有继承默认值前需要给依赖代理、证书和软件源配置的宿主迁移办法。

### 审批应落到真实副作用

[Managed Agents 异步工具安全说明](https://platform.claude.com/docs/en/managed-agents/async-tools-safety)强调批准只约束对应调用，其他调用仍可能继续。这与 Orchest 当前持久审批的暂停范围不同。借鉴点在于把约束放在执行操作本身。即使批准的是退款工具，如果还有其他授权途径能触发同一退款，宿主也要在资源侧落实相同限制。

继续保留 [Pi 分析](orchest-vs-pi-1.8-session-durable.md)中的保守恢复规则。[通用调用状态](../../../crates/orchest/src/session/inspection/report.rs#L181-L198)的 Settled 只说明已有结果记录，[中断闭合](../../../crates/orchest/src/session/log.rs#L674-L696)可能写入 TOOL_OUTCOME_UNKNOWN。外部已成功但未保存结果，和标记刚落盘尚未调用，可能留下相同本地证据。更换执行节点或取得新凭据都不能消除这个歧义。

## 7. 合并 Pi 与 Anthropic 两次分析后的优先级

以下是候选验证工作，不代表已排期。先让现有四阶段在资源变化和断线下给出明确答案，再决定是否引入新抽象。

| 优先级 | 最小交付与归属 | 验收场景 |
| --- | --- | --- |
| P0 | 核心提供一致的工作视图，绑定层统一表达，宿主单独报告外部核验 | 在 #425 等待点丢弃本地缓存并重开，列出待办及更正边界。并发批准不拼接新旧状态，读路径不启动环境。闭合后仍区分未知副作用 |
| P0 | 宿主先实现资源绑定、授权域范例和脱敏审批说明 | 仓库 A 换为 B、同路径不同目标、批准后撤权、检查后换挂载均零误写。相同目标且授权有效的正常接管仍只执行一次 |
| P0 | 核心与宿主共同核对每条启动路径的凭据和隔离范围 | 合成标记只到指定受信目标。脚本、安装、MCP、诊断各自验证。仅脚本强隔离时，其他路径不被误报为 Hard |
| P1 | 核心提供有限历史页、已有来源引用和占用有效期，宿主选择回查策略 | 回读早期 10 条不加载完整后缀。分页时并发追加、撤销权限、替换实例、超大结果均有确定行为。压缩后旧占用失效，累计费用保留 |
| P1 | 核心记录跨进程中断与阻塞原因，宿主负责拉起、资源准备和断线补读 | 同一位置连续中断达到上限后停止。漏通知能重建待办。过期检查点只恢复会话，产物未验证前不推进依赖写入 |
| 按需求 | 宿主试验惰性环境、外部作业核对和多环境协作 | 无工具请求零环境创建。外部成功后强杀只查询不重提。两个独立目标的产物、授权和取消互不串用 |

**建议先扩展 #425 的场景。** 保留成功路径作为对照，在离线批准之后、实际派发之前分别替换工作区、撤销凭据、移除私有参数文件，再在外部成功后丢弃执行环境。每次都核对旧目标和新目标各自的外部流水、恢复报告、日志追加与工具调用次数。先用本地受控夹具验证，只有需要真实隔离保证时才进入宿主集成测试。

## 8. 本次验证与限制

核对的是上述 main 的 Rust 核心、共享绑定、[四阶段联合复查](../../review/session-recovery.md)和已归档验收。Pi 采用同目录分析的 v1.8.0 基线。Anthropic 依据官方文章与文中链接的产品说明，没有访问其内部实现、运行托管服务或复现其延迟数据。

```sh
CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 \
cargo test --locked -p orchest --features sqlite-session,session-evidence \
  --lib --test context_compaction --test session_inspection \
  --test reliable_store --test reliable_input --test reliable_recovery \
  --test durable_approval --test approval_dispatch --test approval_recovery \
  --test approval_store
```

本轮顶层测试 517 通过、0 失败、1 忽略。覆盖 Rust 四阶段旅程、进程中断、次级订阅丢失、隔离声明、脚本环境和 MCP 客户端等已有行为。需要安装 Python 与 Node 包的 cross_language 未重跑，跨语言依据为 [#425 的 CI](https://github.com/jianantian/orchest/actions/runs/50098568258/job/154470608679)。第 3 节读取实验使用仓库外的临时夹具。第 7 节是后续验收建议，未实现或运行。未跑完整工作区、真实多机迁移、外部凭据代理或 OS 级隔离测试。
