# Orchest 与 Bottega 的状态驱动上下文管理与压缩

2026-12-18 · [Orchest main c20e32af](https://github.com/jianantian/orchest/tree/c20e32afa0fce1b55c0a17c9fdf5f90e1a5e5c3a) · [Bottega main ba9a2c9](https://github.com/botiverse/bottega/tree/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55)（包版本 0.3.11，含未发布改动）。复核[原设计 §2.1](../../todo/session-compaction-and-recovery.md)使用的 [0.3.9 源码](https://github.com/botiverse/bottega/blob/481c92ba4a0c7b0a6e30f8ddbdb112404b2860fd/core/src/context.ts)。两个提交的 context.ts 差异集中在读写改走宿主 Disk，核心压缩规则相同。本文是研究与实验记录，不修改现有契约和排期。

## 结论

**Bottega 在历史增长之前就改变了工具和模型交换信息的方式。** 工具改变应用状态，返回简短回执。模型通过有容量上限的窗口看到状态。平时沿用上次画面并补充变化，必要时丢弃这段对话记录，直接从应用状态重新画一份当前画面。整个替换过程不请求模型写摘要。能保留多少任务信息，取决于应用存了什么、当前能展示什么，以及模型有没有主动记下关键决策。

Orchest 目前从会话事件生成消息投影，窗口吃紧时主要通过模型概括旧消息。第一阶段已经保护指令、工具配对、用户更正和提交边界，也允许宿主临时补充材料。**缺口在于运行时无法证明一组旧观察已经由当前状态充分替代。** 给旧消息再追加一份最新目录，并不能让旧目录安全退出模型输入。

建议优先在同一段真实工具轨迹上，对明确可重建的观察，用一份有预算、来源和版本的当前视图替换旧内容。保留用户原话、未决承诺与执行账本，只在剩余历史仍放不下时做摘要。先证明整份替换能让任务继续，再做增量和缓存优化。

| 一份状态满了怎么办 | Bottega 默认 snapshot | Orchest 当前 main | 建议验证 |
| --- | --- | --- | --- |
| 同一文件读十次 | 多次动作和回执可暂留，窗口保存当前可见内容，重绘时旧记录退出 | 如果工具每次把正文作为结果，正文可重复进入历史，直到压缩 | 一份当前内容，加必要的旧版引用、决策和可校验回执 |
| 决策只出现在旧回答里 | 重绘后可能丢失 | 依赖摘要质量，原始日志仍可查 | 明确记录需要延续的决定与依据，禁止凭“同一文件”删除 |
| 用户在重绘时更正范围 | 取决于新画面是否承载更正 | 尾部更正有独立保护 | 保持原文、角色、纳入顺序及工作身份 |
| 外部操作结果未知 | 画面可以反映应用所知状态 | 派发账本和中断闭合控制恢复 | 任何重绘都不能把未知改成成功或允许重派 |

## 1. 跟踪一次真实的重绘

### 1.1 从 5,069 到 389，具体消失了什么

在上游 [context.test.ts 的 stream(20)](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.test.ts#L357-L394) 副本中只增加读取观测值的代码。两个测试应用分别提供可以转动的旋钮和对话窗口，窗口预算 3,000，推导出的消息空间为 6,000。第 4、6 步前用户发言，第 8 步模型只给文字回答，其他步调用工具。下面按本次运行的模型输入统计，回答和操作均由测试替身生成。

| 请求步 | 输入形态 | 估算总量 | 估算复用量 | 旧工具结果条数 | 第 4、6 步用户文字 | 第 8 步回答 |
| ---: | --- | ---: | ---: | ---: | --- | --- |
| 1 | 首次全屏 | 137 | 0 | 0 | 尚未发生 | 尚未发生 |
| 2 | 上屏、回答、回执、变化 | 322 | 137 | 1 | 尚未发生 | 尚未发生 |
| 9 | 沿用记录再追加变化 | 2,087 | 1,757 | 7 | 两条均可见 | 可见 |
| 17 | 同上 | 5,069 | 4,689 | 15 | 两条均可见 | 可见 |
| 18 | 截断提示和新全屏 | 389 | 0 | 0 | 两条均可见 | 不可见 |
| 19 | 新全屏、第 18 步回答与回执、变化 | 769 | 389 | 1 | 两条均可见 | 不可见 |

第 17 步的 5,069 仍低于 5,400。下一次判断还会加上刚产生的回答、回执和准备发送的变化。第 18 步没有把 15 条结果缩成一段文字，也没有留下固定的最近 N 轮。用户文字仍可见，是因为 [hall 测试应用](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.test.ts#L250-L267)把它们写进了窗口。第 8 步的回答与其推理签名没有出现在新请求里。这里测量的是输入内容及本地估值，不能据此断言任务质量相同或推算实际账单。

### 1.2 反例：已经记录的用户消息也可能没有展示

在同一夹具另建两组临时副本。第 18 步调用 answer 之前追加第三条用户消息，把上一条 record.at 调到缓存寿命之外以强制重绘。对照组正常渲染，另一组仅在 hall.hear 中跳过这条消息的窗口追加，仍写入 turns 的来源。其余逻辑相同。

| 观测 | 正常窗口 | 仅记录，窗口未显示第三条 |
| --- | --- | --- |
| 第 18 步是否重绘 | 是 | 是 |
| 完成本步后 record.heard | 3 | 3 |
| 第 18、19 步模型能否看到第三条 | 两步都能 | 两步都不能 |

原因在 [snapshot.begin](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.ts#L542-L605)。先按 heard 取出新增用户消息，随后非首次整屏替换清空保留集合，下一份 record 用全部用户消息数更新 heard。游标表示处理过多少条来源记录，不能单独证明对应文字进入了本次输入。这里刻意改变了测试应用，未证明默认聊天应用会丢消息。对通用 SDK 而言，这足以说明宿主渲染不能替代用户输入纳入协议。

## 2. 什么状态让整段历史可以退出

### 2.1 三种数据不要混在一起

| 数据 | 写入和读取位置 | 重绘时如何处理 |
| --- | --- | --- |
| 应用和工作区状态 | [WindowState](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/workspace.ts#L278-L343)保存窗口身份、内容、应用私有状态和布局信息，应用也可以使用独立文件或外部服务 | 应用当前能提供的内容才可能再次进入画面 |
| 模型近期记录 | [SnapshotRecord](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.ts#L396-L434)保存条目、已展示窗口、行标识、用户位置、请求顺序和时间 | 非首次重绘丢弃旧条目，建立新的记录起点 |
| 运行轨迹与原始来源 | [record.ts](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/record.ts#L1-L25)负责运行记录，[聊天日志](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/apps/chat/log.ts#L1-L37)在会话旁独立追加 | 可诊断或另行查询。每次重绘不会自动重放全部轨迹 |

工作区保存的 snapshot 文件、上下文策略 snapshot、当前发送的 screen 也有区别。前者可包含应用状态和近期记录，策略决定取舍，screen 是预算内的文本。把屏幕描述当作应用数据库会丢信息，把每次数据库快照都追加进 prompt 则无法控制增长。

### 2.2 为何工具回执可以很短

以 [terminal](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/apps/terminal/index.ts#L292-L307) 为例。动作把命令输出放入窗口，更新目录和退出码，返回的 note 可以只包含退出码和输出行数。[resultsOf](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.ts#L626-L642)按调用次序将 note 变成对应 toolResult。模型通过后续窗口变化看到输出。重绘只读已有状态，不会为了恢复输出再次执行命令。[窗口缓冲区](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/workspace.ts#L810-L825)本身也有限制，长期有用的结果需要另存。

[编辑器](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/apps/editor/index.ts#L220-L278)读取文件时把内容和显示区间放进状态，按区域生成窗口。**重绘不保证每次重新读磁盘。** 外部进程改写了文件，应用必须有刷新或校验机制，才能称为最新版本。对于历史版本比较、测试证据、一次性 API 返回，当前文件无法替代当时的事实。

Bottega 把容易被遗忘的任务信息交给不同应用管理。

- [tasks](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/apps/tasks/index.ts#L1-L63)记录工作项和验收条件，原始要求可以被明确抄入计划。
- [journal](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/apps/journal/index.ts#L1-L30)将发生过的动作压成便于浏览的短记录，长度受限。
- [notes](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/apps/notes/index.ts#L1-L32)保留主动记下的事实。关闭来源窗口后，仍可在笔记中找到它们。
- [系统提示](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/prompt.ts#L145-L162)告知模型旧记录可能被窗口替换。没有进入这些载体的结论不会凭空重现。

这解释了为什么只移植一个压缩函数不够。必须先定义状态由谁维护、什么时候更新、哪些事实不能由当前状态覆盖，以及信息缺失时怎样重新取得。

## 3. 从一次模型请求追到下一次

### 3.1 调用链与提交时机

1. [beginStep](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/step.ts#L152-L166)先接纳 inbox，再调用策略 begin，捕获模型决策时的画面并生成系统提示。系统提示单独构造，记录被替换不意味着系统提示消失。
2. [contextOf](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.ts#L97-L113)选择策略。默认 snapshot，开启 fresh-screen 才走 fresh。[独立循环](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/framework/loop/loop.ts#L442-L490)把生成的 messages 交给模型。
3. 模型给出调用后，应用执行动作、修改状态并产生 note。[finishStep](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/step.ts#L215-L244)调用策略 finish，确认 inbox、推进步数、更新估算并保存工作区。
4. [snapshot.finish](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.ts#L607-L642)在本次展示的记录末尾追加非空回答和结果，更新序号与时间。下一步所用的对照基线是上一步展示给模型的窗口，动作刚产生的变化要到下一步才会显示。

这里有两个时间点。模型决策依据是动作之前的屏幕，下一份状态反映动作之后的世界。若在执行工具后才取差分基线，下一步可能误判刚发生的修改已经展示。

### 3.2 为什么 snapshot 平时也在携带历史

[增量路径](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.ts#L531-L605)沿用上次记录，加上守卫提示和新增用户消息，再计算当前窗口相对上一次展示的变化。模型请求通常仍包含之前的屏幕、回答、工具回执和旧变化。增量描述的是**本次追加哪段内容**，不能理解成服务端只收到一个补丁。

- [trackDamage](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/render.ts#L538-L551)对渲染块做摘要，标记窗口多久没有变化。窗口的物理位置或每次访问时间不能替代这一信号。
- [renderDelta](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.ts#L287-L323)比较已展示行的短哈希，列出关闭的窗口，新窗口给完整块，已有窗口只展开变化。声明为 transcript 的窗口在增量中跳过，依靠记录承载对话。
- [diffBlock](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.ts#L329-L370)保留标题，用行级最长公共子序列匹配相同行，连续至少两行才折叠。新块行数没有减少时直接用原块。它是供模型阅读的提示，不是可逆补丁。表格的时间和空间均随前后行数乘积增长，大文件需要先限制可见范围。
- [joined](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.ts#L123-L154)把连续用户消息合并成多个内容块，换行加在后块开头，让旧前缀尽量稳定。应用变化与真正的用户指令在 Orchest 里仍应保留不同来源和可信度。

### 3.3 Fresh 与默认策略的差别

[fresh](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.ts#L171-L205)每次生成一个完整的用户消息，不积累自己的回答和回执记录。它仍跟踪变化，把稳定部分尽量排在前面，比较公共前缀并安排缓存标记。[Pi 宿主](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/hosts/pi/bottega.ts#L62-L70)明确开启这个模式，在 [context 回调](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/hosts/pi/bottega.ts#L303-L325)返回生成的 messages，同一步重试可复用准备结果，turn_end 再提交。

Orchest 的 CurrentState 测试把最新资料加到已有历史末尾。它证明了按次注入可行，与 Fresh 独占本次消息集合、Snapshot 持续维护展示记录都有差别。

## 4. 窗口快满时怎样做决定

### 4.1 先限制当前画面，再给历史留空间

如果工作区本身有 100 万 token，重画一次同样会超窗。Bottega 依靠两个预算层次避免这个问题。

1. **请求层。** [screenBudget](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/workspace.ts#L136-L158)结合配置、模型容量、输出预留、固定开销和估算比例得出画面空间。标准宿主的 [screenFor 与 roomFor](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/bottega/src/config.ts#L138-L179)单独计算消息空间和窗口预算。Snapshot 给窗口的目标约为可用空间的一半，扣除画面附加开销，受最小预算和 16,000 上限约束。Fresh 不套用该折半与上限。16,000 限制的是这条配置路径的窗口预算，不能解释为整个模型请求的硬上限。
2. **窗口层。** [divide](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/layout.ts#L161-L205)先分给固定窗口，剩余按权重分配，需求少的窗口退回多余份额。[sliceUnder](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/render.ts#L93-L137)再按标题、固定行和正文预算选择显示范围。内容可在状态中存在而不进入当前请求。
3. **空间不足与长期静止分别处理。** [allocateBudgets](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/layout.ts#L77-L111)在最低份额叠加后超限时，优先折叠较久没有变化、允许让位的窗口。[standDownStale](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/layout.ts#L134-L155)只在整屏重绘时额外检查 20 步未变的较大窗口，跳过固定、锁定、主窗口和焦点等情况。折叠留下可重新展开的线索。如果所有窗口都不能让位，分配器可能带着超额返回，仍需最终校验。

[本地文本估计](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/render.ts#L29-L39)以字符串长度除以 4 向上取整，最少 1。[step.ts](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/step.ts#L221-L244)用不含图片的请求反馈校正 [token 比例](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/tokens.ts#L91-L138)，分别考虑固定开销和动态内容。这个近似方法尤其需要用中文、代码、媒体和不同提供方的数据验证。

### 4.2 决策规则及边界

把 [planCompaction](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.ts#L497-L521) 和 [snapshot.begin](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.ts#L531-L605)合起来，得到如下等价的决策顺序。room 是留给消息的空间，记录估值包括上次截断提示、旧条目和本次新来的用户内容。

| 条件，按先后判断 | 这次发送什么 |
| --- | --- |
| 首次建立记录 | 保留已有非屏幕条目，加第一份全屏。首轮分支不走 90% 比较 |
| 非首次，距上次完成超过 5 分钟、成本规则触发、应用列表改变或缺少有效画面基线 | 截断提示和新全屏 |
| 其余情况，记录估值加本次变化 **小于等于** 0.9 × room | 保留记录并追加变化。恰好等于阈值仍可追加 |
| 其余情况，超过阈值或无法提供增量 | 截断提示和新全屏，旧条目保留数为零 |

例如 room 为 6,000，已有记录估值 5,100，新变化为 300 时可以追加，301 时重绘。**判断对象是即将发出的请求。** 新画面的大小另由布局控制。旧内容被替换后，即使推理不再需要旧请求，宿主仍可能有独立的原始记录。

### 4.3 为什么缓存还热也可能重绘

[cheaperWhole](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.ts#L451-L496)只看最近一份完整屏幕之后的条目。每遇到一次 change，按当时累积的后缀 token 计算一次历史重读成本。重绘代价用上一次整屏的写入价格，加上将被舍弃的模型回答按输出价估算的价值。

```text
累计重读成本 = Σ（每次 change 之前已累积的后缀 token × 缓存读取单价）
重绘估价     = 上次整屏 token × 写入单价 + 后续回答 token × 输出单价
累计重读成本 >= 重绘估价  →  允许提前重绘
```

例如统一用相对价格计，读 1、写 4、输出 8，整屏 1,000、后续回答 200，门槛就是 5,600。即使当前后缀只有 1,200，多次重复读取也可能跨过门槛。这里是历史累计值，不能用当前后缀一次的价格代替。写价来自[模型目录](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/bottega/src/config.ts#L150-L166)，无专门写价时取普通输入价。缺少有效读写价时跳过这个判断，超时规则仍然适用。

局限也很明确。五分钟是实现假设，输出价只是对丢弃回答价值的近似，短短一句不可逆决策可能比几千 token 的原文更重要。字节前缀相同、估算复用和实际命中缓存是三个不同指标。Orchest 可以记录候选方案的成本，但任何价格信号都不能允许删除受保护内容。

### 4.4 失败后基线如何处理

[重试测试](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/context.test.ts#L473-L510)连续调用 beginStep，前一次没有 finish，变化仍会再次出现。关键在于比较对象仍是已完成的 record.blocks。begin 期间会改变内存中的标记、写展示文件，失败路径也可能保存失败信息，不能把 begin 理解成完全无副作用的纯函数。

[独立循环](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/framework/loop/loop.ts#L194-L250)对部分失败做有界重试，识别到容量拒绝后会尝试调小预算。[refused](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/tokens.ts#L150-L153)把请求估值的约 66% 与下限比较。宿主、预算下限和错误识别决定是否真的缩小。Orchest 当前对明确的服务端超窗停止，不应因为引入新投影而静默改变重试契约。

[Workspace.save](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/workspace.ts#L635-L637)保存工作区数据，本地 [Disk.write](https://github.com/botiverse/bottega/blob/ba9a2c9c41373ec6ca4b2414eb6e1e5e54851a55/core/src/disk.ts#L107-L126)先写旁路文件再重命名。单文件完整替换不提供跨聊天日志、外部工具副作用、模型调用和工作区的统一事务。模型请求重试、工具重派与进程接管必须分别讨论。

## 5. Orchest 最新 main 已有什么

### 5.1 当前模型请求路径

| 环节 | main 的实现 | 与 Bottega 的关键差距 |
| --- | --- | --- |
| 工具返回 | [Structured](../../../crates/orchest/src/tool/mod.rs#L87-L101)分离 model_output 与 details。[运行时](../../../crates/orchest/src/run/actor.rs#L2749-L2781)把前者放进结果，后者发往事件，两者均可能被截短 | 已能返回短回执。details 无法单独保证完整、耐久、可重建。需要持有状态的来源和可回读身份 |
| 形成活动历史 | [SessionProjection](../../../crates/orchest/src/session/log.rs#L256-L310)折叠事件，组装持续指令。[Compacted](../../../crates/orchest/src/session/log.rs#L388-L406)替换活动消息，原始事件仍在，Handoff 清掉私有指令 | 消息有角色和调用 ID，缺少观察对象、版本、替代关系、展示基线 |
| 每次请求准备 | [actor](../../../crates/orchest/src/run/actor.rs#L1356-L1407)复制干净历史再运行 before_model，失败后重新准备，可接纳新更正 | Hook 能临时改写，但没有标准方式证明旧内容可以退出，也没有成功展示后的差分提交协议 |
| 超窗预检 | [ContextBudget](../../../crates/orchest/src/run/context_budget.rs#L34-L59)考虑可知窗口、工具定义和输出预留。[preflight](../../../crates/orchest/src/run/actor.rs#L1564-L1647)允许缩减可选材料，需识别唯一连续的原历史才能安全替换 | 直接在 Hook 中删除历史中间的十个旧结果，可能使超窗处置找不到原历史。无法靠注入新内容解决 |
| 常规压缩 | [默认关闭](../../../crates/orchest/src/run/config.rs#L525-L575)。启用默认配置后按响应输入加输出占比达到 80%、消息数和 5 步冷却判断，近期目标 10 条。[紧急预检](../../../crates/orchest/src/run/compaction.rs#L47-L143)使用安全切点，可绕过常规冷却 | 80% 基于上一次响应，Bottega 的 90% 基于拟发送记录，直接调整数字无法获得状态重建 |
| 替换与提交 | [prepare](../../../crates/orchest/src/run/compaction.rs#L168-L317)保护系统消息、尾部更正和工具配对，旧消息序列化后交给同一模型无工具摘要。有效文字以 User 角色和 Context summary 前缀替换旧段。[提交](../../../crates/orchest/src/run/actor.rs#L2212-L2275)追加事件 | 摘要需要推理，可能漏掉关键语义。主路径没有从已验证状态直接生成无摘要替换的分支 |

本地超窗时先缩减、再尝试摘要，调用前、返回后与普通重试共享每步一次摘要的限制。摘要本身也要能放下。常规优化失败保留已有响应，预检仍放不下则停止。可见窗口未知时不能承诺一定放得下。详见[第一阶段验收](../../archive/iteration/context-compaction/verification.md)。

### 5.2 对前次研究的修正

[原有 compare_history_and_rebuild](../../../crates/orchest/tests/context_compaction.rs#L89-L190)给历史组加入大量模拟资料，重建组在创建历史时已经排除了这些资料，再通过 Hook 注入 B。这个测试确实证明了更正、配对和按次材料在恢复时的行为。**它没有让两个策略接收同一份膨胀历史，也没有验证运行时能够移除已入账的旧观察。** 因此不能以组间 token 差额证明已实现 Snapshot 压缩。

[Pi 分析](orchest-vs-pi-1.8-session-durable.md)关注输入边界、审批与工作状态，[Managed Agents 分析](orchest-vs-anthropic-managed-agents.md)关注持久历史、执行资源与凭据。Bottega 补上的问题是“哪些数据应该进入下一次模型输入”。三者分别约束继续执行的资格、外部状态是否可信和模型该看到的内容。历史检索有助于找回省略材料，却不能自行判断哪些材料可以省略。

## 6. 建议的最小设计

### 6.1 先选一个能证明替代关系的工作负载

第一项实验选只读文件观察与可查询的测试结果。应用维护文件视图和测试报告，Orchest 保留调用、结果与版本引用。以下示例是候选设计，现有 SDK 尚无这些字段。

| 原始事实 | 当前请求中可显示什么 | 替代条件 |
| --- | --- | --- |
| 读过 A.rs 的 v1 到 v10 | 最近版本的相关行，旧版以来源引用和必要回执表示 | 文件身份、工作区、范围和版本都可验证，任务只需要当前内容 |
| 用户要求“比较 v2 和 v10” | 两份指定版本或已核验的差异 | v10 无法覆盖比较所需的 v2，缺失时报告无法比较 |
| 第一次测试失败，第二次通过 | 最近报告、所测提交和仍有用的失败证据 | 对应同一项目、用例和代码版本才能表达当前状态。代码改变后旧通过记录只能证明过去 |
| 用户限定“禁止发布”，之后更正范围 | 按原角色保留有效约束与尚待处理的原文 | 窗口来源无权覆盖这些内容 |
| 已批准写入、已派发但结果未知 | 明确显示待核对状态 | 读取当前文件不能替代派发账本，不允许自动再次写入 |

对新工具，优先将大正文放到宿主可授权读取的状态存储，在普通结果里保留简短说明和稳定引用。对于**已经存在的大结果**，只有能用调用身份、版本摘要和可见范围证明覆盖时，才生成缩短的投影。旧日志缺少证据时继续走现有摘要路径。两条路径都不能仅凭工具名、参数路径或新旧文本相似判断语义等价。

### 6.2 谁维护哪些数据

| 责任方 | 需要维护或提供 | 必须避免 |
| --- | --- | --- |
| 宿主、工具或应用 | 稳定对象身份、资源代次、版本、作用域、观测时间、可见范围、所需权限、有限内容和失效条件。区分完整视图与局部片段 | 把局部读取声明为完整状态，重绘时重新执行命令，使用凭据原文作身份 |
| Rust 核心 | 保留不可替代的消息和未决事实，校验来源与事件映射、调用配对和预算，管理候选、差分基线与提交 | 理解任意业务对象、代替宿主授权、把旧状态提升成可信系统指令 |
| 存储与证据层 | 完整会话事实、已提交的活动投影、来源引用、缺失原因、必要的版本与摘要。敏感正文按授权和保留规则处理 | 把可能丢失的通知当存储，把内容摘要误当成可恢复的正文 |
| Python / Node | 暴露选项、能力和可核对的报告，复用 Rust 决策 | 各自再实现一次切分和权限规则 |

已有 [projection_origin](../../../crates/orchest/src/session/evidence/lineage.rs#L26-L103)支持普通消息、成组结果、替换槽位的来源追踪。它依赖可选证据，不能将来源缺失默认为已覆盖。新增决策所需的最少身份必须在未开启 session-evidence 时也能验证，详细观测可以继续可选。Key、版本、来源与内容哈希分别回答“是谁、哪一版、来自哪里、字节是否相同”，互不替代。

### 6.3 怎样接入当前压缩流程

以下是建议的选择顺序。先只做完整重绘，把增量视为可丢弃的优化。

```text
读取同一投影位置的历史、指令、已纳入更正和调用状态
    ↓
按当前授权解析可替代的观察，取有界视图与来源证明
    ↓
普通请求可用且未达到策略阈值 → 沿用现有请求
    ↓ 需要缩减
收回可选材料 → 核对哪些历史可被覆盖 → 构建整屏候选
    ↓
校验角色、受保护输入、回执配对、授权、版本与最终请求预算
    ├─ 通过且有收益 → 提交替换，额外摘要调用为零
    ├─ 仍过大 → 缩小可见范围，必要时只摘要不可重建的旧历史
    └─ 证据不足或权限变化 → 保留仍获授权的历史或停止，不能回退发送已撤权内容
```

具体实现可从以下边界入手。

- 在 [工具结果组装](../../../crates/orchest/src/run/actor.rs#L2749-L2781)以及[并行结果路径](../../../crates/orchest/src/run/actor.rs#L3451-L3482)关联来源。优先保持原调用与短回执一一对应。若要移除整组，必须验证组内所有调用已结算、无待审批或未知结果，连同同一 Assistant 消息里的文字决策一起检查。不得留下孤立 ToolResult。
- 在 [preflight](../../../crates/orchest/src/run/actor.rs#L1564-L1647)与[返回后优化](../../../crates/orchest/src/run/actor.rs#L2234-L2275)共享候选生成和校验。原有 before_compact 只能参与候选准备，不能直接返回“已验证、无需摘要”的替换。重绘需独立于摘要额度，限制每步准备次数、来源读取量和超时，避免循环。
- 新投影中把“当时收到的结果”和“现在观察到的值”分开。旧回执可以写“当时读到 v2，正文见引用”，不能把 v10 正文伪装成 v2 调用结果。当前视图作为带来源的普通数据进入请求，不允许它覆盖高优先级指令。
- 最终复核应作用于**实际发给模型的同一份输入**，包括 Hook 临时内容、工具定义和输出预留。验证之后不能再次运行有副作用的渲染或 Hook。对模型、工具定义和授权域变化重新计算预算与可见性。
- 第一版可先做不落盘的对照投影，验证覆盖关系与效果。生产化前明确 [Compacted](../../../crates/orchest/src/session/log.rs#L388-L406) 的替换消息是否足以重放。如果恢复依赖新增来源事实，必须先更新事件契约和 schema 校验，不把不可缺的事实藏进可选遥测。旧会话没有来源时关闭自动替换。

### 6.4 区分已提交的投影和已经展示的变化

这两件事发生在不同时间。Orchest 允许预检通过后提交压缩，即使随后的普通模型请求失败，压缩仍可重放。Bottega 的增量比较则需要知道上一份展示是否已经完成。若把两者共用一个游标，失败后可能永远漏掉一次更正。

| 中断位置 | 下一次准备必须满足 |
| --- | --- |
| 取状态或校验时失败 | 无半份投影进入日志。原历史仍需通过当前权限检查 |
| 压缩已提交，模型尚未成功返回 | 沿用已验证投影，不推进展示基线；重新包含尚未确认的材料，允许接收新的更正 |
| 回答成功，工具刚改变应用状态 | 差分以当时发出的视图为基线，新动作产生的状态仍需显示 |
| 崩溃后基线不可证明、策略版本变化或切换 Agent | 放弃增量，按当前授权重绘。不能沿用旧 Agent 私有指令或越权恢复旧内容 |
| 审批期间收到更正，或派发结果未知 | 沿用[四阶段旅程](../../archive/iteration/session-recovery-e2e/prd.md)的决定、派发和纳入顺序。显示状态不触发批准、取消、重新提交或重派 |

差分基线可以丢失，丢失的代价应该只是一次重绘。可靠输入的接收与纳入仍由 [InputV1](../../../crates/orchest/src/session/input/projection.rs#L8-L65) 管理。模型收到的候选、调用成功、用户工作完成也要分别记录，不能把响应成功等同于模型理解了每条内容。

## 7. 怎样证明这比现有方案更好

### 7.1 先做两个公平的对照

**实验 A，处理同一份已膨胀的历史。** 固定会话事件、模型、工具定义、窗口和权限。让四组从同一份含十次读取、一次用户更正、一次并行调用、两次测试和一个关键决策的日志开始。额外的版本与正文存档对四组同样可用。比较现有摘要、单纯 Hook 追加、只做整屏替换、整屏加摘要兜底。每次还要跑一份没有可信版本映射的日志，任何策略都不能猜测覆盖关系。

**实验 B，从新任务开始改变结果表达。** 固定相同工具动作和原始返回字节，一组直接把正文放入模型结果，另一组保存可验证正文、返回简短回执和状态视图。两组的上下文从第一步就不同，单独报告这种长期收益，不能归因于一次压缩算法。先用录制轨迹核对输入，再用真实模型检查任务正确率，避免强制相同动作掩盖模型决策退化。

| 必测场景 | 不能妥协的结果 |
| --- | --- |
| 当前版本任务与跨版本比较任务 | 前者只需一个当前正文且可零摘要继续。后者仍能引用指定的两版和正确行号 |
| 消失的关键决定、重绘同时抵达的新更正 | 可说明决定来源，用户更正原文在应纳入的请求可见，不依赖窗口是否展示 |
| 局部读取、同名异仓、权限撤销、外部改写 | 不发生错误替代，不向普通或摘要请求发送禁止内容，不把旧数据描述成当前事实 |
| 超大单行、中文、二进制、持续增长的工具输出 | 先限制来源、行数和字节，再计算模型预算。放不下时有明确原因，不能无限生成候选 |
| 并行调用、待审批、未知结果、失败后重启 | 保留配对、顺序、可靠输入状态及审批边界。额外执行原工具次数为零 |
| 稳定前缀与高频变化，缓存热、冷、价格未知 | 实测命中与估计分列。没有价格时仍可按容量安全运作 |

分别统计任务成功率、关键事实找回率、误删、越权、工具重派、摘要请求数、每步输入及输出、缓存读写、总成本、首 Token 和整轮 P50/P95、投影准备耗时、内存峰值、日志与外部状态体积。用 [TokenUsage](../../../crates/orchest-protocol/src/response.rs#L23-L38) 和[已有价格配置](../../../crates/orchest-protocol/src/options.rs#L185-L213)做可用性检查，未上报的缓存量不能视为已证实零命中。材料转移到外部存储的开销也要计入。

### 7.2 建议实施顺序和停止条件

| 顺序 | 最小交付 | 何时才进入下一步 |
| --- | --- | --- |
| 1 | 只读文件与测试报告的状态来源、双轨迹对照、逐条覆盖清单。只生成候选，不影响线上请求 | 所有受保护事实可核对，至少一个同历史超窗样本在无需摘要时可放下，缺证据的样本拒绝替换 |
| 2 | 显式启用整屏替换，接入预检、常规压缩、重放和三端只读报告 | 现有四阶段及新增故障用例通过。无额外副作用，真实任务正确率不因丢失关键材料下降 |
| 3 | 维护成功展示基线，按来源版本生成有限增量。缺基线直接整屏 | 对稳定状态有持续收益。若变化过多、前缀无复用或差分计算更贵，保留整屏即可 |
| 4 | 按实际提供方反馈选择继续追加、提前重绘或摘要 | 有真实缓存价格与命中观测，比较总成本和长尾延迟后再决定是否启用 |

不建议直接移植桌面窗口模型、把所有工具结果改成短字符串、让模型自行决定哪些用户输入可以遗忘，或把 90%、五分钟和 16,000 当作跨模型常量。按 [Orchest 的概念边界](../../polaris/concept-boundaries.md)，工具仍通过 Tool 执行，MCP 负责传输，Skill 提供过程知识。宿主可用这些现有能力维护状态，SDK 负责确定何时允许替换和怎样验证。

## 8. 复核与限制

**Bottega。** 在仓库外检出 ba9a2c9，使用 Node 24.21.0、pnpm 11.25.0，根据锁文件仅安装 core 所需依赖，禁用安装脚本。以下 8 个文件共 83 项测试全部通过。

```sh
pnpm --filter @bottega/core install --ignore-scripts --frozen-lockfile
cd core
node --test src/{context,render,layout,step,turn,tokens,marks,disk}.test.ts
```

第 1 节在独立临时副本上额外运行。复现第一张表时，在 stream 循环取得 begun 后记录 total、reused、painted，统计 begun.messages 中 role 为 toolResult 的数量，在序列化后的消息中分别搜索测试用户文字与第 8 步回答。运行原有 20 步用例，保留原断言。复现第二组时单独调用 stream(20)，在第 18 步 answer 前调用 personSays 加入第三条并设置 record.at 为 Date.now() 减 CACHE_TTL_MS 再减 1,000 毫秒。对照两种 hall.hear 实现，输出第 18、19 步的消息与完成后 heard。未修改上游仓库的提交，未使用真实模型或缓存服务。

**Orchest。** 已 fetch 并确认本地 HEAD 与 origin/main 都为 c20e32af。本次使用以下命令。

```sh
CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 \
cargo test --locked -p orchest --features sqlite-session,session-evidence \
  --lib --test context_compaction --test approval_recovery \
  --test reliable_input --test session_inspection
```

首次运行中 [journey::four_stages 的更正提交](../../../crates/orchest/tests/approval_recovery/journey.rs#L104-L116)返回 Busy，测试中止。追加 `-- --test-threads=1` 串行复跑一次，随后原命令默认并发复跑三次，四次均为 507 通过、0 失败、1 忽略，按顶层汇总。首次冲突原因未定位，不能把复跑成功视为问题已修复。忽略项 cross_language 需要安装 Python 与 Node SDK。本轮未重跑完整工作区或跨语言矩阵。

第 6、7 节是建议设计与验收条件，尚未在 Orchest 实现。本文的 Bottega 观测只说明脚本轨迹的请求构成，没有验证移植后的收益或真实模型的长期任务质量。
