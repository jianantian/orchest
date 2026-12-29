# 独立验收 Orchest SDK

需要 Rust stable、uv、Python 3.12 和 Node 22。在仓库根目录运行检查。

~~~sh
bash examples/sdk-maturity/check.sh
~~~

正式发布前，在生成候选的本地镜像后设置 `ORCHEST_CANDIDATE_DIR` 为候选目录的绝对路径，使用该目录下的三端归档。未设置时使用公开版本。首次运行需要访问包仓库。临时消费项目同时安装 TypeScript 7.0.2 和 @types/node 26.6.2，不读取仓库根项目的 node_modules。脚本在临时目录安装 0.10.0 并核对版本与 Rust 来源，无需产品库、工作区依赖覆盖、外部模型或密钥。依赖解析遵循当前平台及注册表，比较两次耗时时请另行固定工具链、传递依赖和缓存。

临时项目直接复用[公开接口测试](../../crates/orchest/tests)，方便比较稳定包与仓库行为。

| 任务 | 检查内容 |
|---|---|
| 长任务与恢复 | host_controls 验证接纳、提前取消与未确认。durable_approval 使用仓外工具与模型，验证审批和恢复。committed_results 让 Python、Node 读取 Rust 写入的同一 SQLite，含无效位置和过期地址 |
| 流式对话 | host_completion 区分预览、来源、根输出与宿主接纳 |
| 单次调用 | atomic_completion 检查停止原因、JSON、暂时与永久错误，成功重试后只返回最终结果 |

## 自动反馈

[三类反馈窗口与离线校验](feedback-contract.md)说明如何分别核对宿主回执、已封存的 SDK 运行和产品验收。

需要持续轮询、重启补收、[覆盖日报与版本对照](feedback-relay.md#日报和版本对照)和撤权清理时，参见[同机自动回流手册](feedback-relay.md)和 [galac 隔离联验记录](../../docs/iteration/sdk-feedback/issues/007-local-relay/results.md)。

首次接入可从[宿主反馈指南](../../docs/guide/feedback.md)开始。只想演练本机回执交接时，运行 `python3 -B examples/sdk-maturity/feedback_demo.py`。它使用模拟时钟和合成计数，无需安装 SDK。

运行 `bash examples/sdk-maturity/check.sh`，查找 `Synthetic SDK feedback`。验收脚本会在隔离目录为 [Rust 文本消费者](delivery.rs) 启用写入，并自动核对[读回结果](feedback_report.py)。九组任务使用合成模型，临时目录结束即清理。Python 和 Node 仍只参加原有交付对照。

### 接入位置

[feedback.rs](feedback.rs) 是可复用的 Rust 宿主示例，使用 orchest 0.10.0、serde_json 1 和 tempfile 3。正式 SDK 默认不保存或传输这份反馈。宿主一次接入后无需用户逐项提交。参考 [delivery.rs](delivery.rs) 中的三个观察点。

1. 启动时创建共享的 `Feedback::new([0, 10, 0], true)`。版本来自宿主核实的制品，第二项标出合成样本。将单个进程、制品、环境和工作流分开。每次根运行调用一次 `begin()`，不要在每次模型尝试、子事件或补读时重复调用。
2. 在已有主流循环中调用 `observation.observe(&event)`。只数直接观察到的模型重试、工具派发、上下文压缩及存在丢事件提示的运行。事件数在观察结束后计入。未接主流或事件缺失时不能推断实际次数。
3. 排空主流后复用根结果和宿主已有的接纳判定，调用 `observation.finish(outcome.as_ref().ok(), verdict)`。未做业务校验时传 `None`。提前退出使观察器被释放时计入未知。审批等待单列。不要由预览、结束事件或 EndTurn 自动推断业务成功。

### 本地读取

已有宿主指标出口可按周期读取 `feedback.snapshot()`。独立文件模式由宿主在启动时调用 `feedback.publish(path, period)`，保留返回的写入器，停机时在请求路径外 `close()`。选择宿主控制的私有目录和专用文件，每个进程实例使用新路径。按自定周期原子替换文件。失败只更新内存里的写入错误数，恢复后可见。启动和最终写入错误由宿主处理。

例如，宿主每分钟写入一次，已有巡检任务可如下读取最新状态。路径由接入方提供。程序仅输出本地 JSON。

~~~bash
python3 examples/sdk-maturity/feedback_report.py "$SNAPSHOT" --max-age-seconds 180
~~~

- `observed` 和 `idle` 分别表示观察到启动、有效快照中没有启动。缺失、过期、不可读、格式错误会返回非零状态且不回显文件内容。只读可信的本地常规文件，按文件修改时间判断新鲜度。
- 每份快照累计到当前进程的最近一次写入。读取端用最新值替换旧值，不能相加。启动数等于活动数加各根结果之和。`assessed` 是有判定的运行数。没有判定、没有账单、没有任务关联时不计算业务合格率和成本。
- `review` 提示已接纳截断或观测缺口。只输出固定字段，拒绝陌生标签。生产样本即使经过聚合也应按宿主授权限制访问与保留。
- 进程强杀可能丢失最后一个周期，旧快照里的活动项不能判为失败。示例没有跨进程去重、集中上传或持久重放。宿主需自行清理过期文件。详见[验证结果与边界](../../docs/iteration/sdk-feedback/issues/001-automatic-feedback/results.md)。

## 宿主覆盖率与本地回流

[F2 试点](../../docs/iteration/sdk-feedback/issues/002-galac-feedback/results.md)适用于同一受信用户的 POSIX 本机环境。宿主和维护者是两个进程。只交换已关闭窗口的汇总。保留 F1 的累计快照用于查看当前进程，两种文件不能混用。

### 宿主侧

将 [feedback.rs](feedback.rs) 与 [feedback_window.rs](feedback_window.rs) 放在同级模块，沿用 F1 依赖。为每个来源、工作流、环境、SDK 制品和独占写入者分配单独的一对私有目录。标签由部署配置确定，不从用户请求提取。

1. 按宿主登记时间分配互不重叠的 UTC 窗口，区间为左闭右开。每个窗口创建一个 `Window::new([0, 10, 0], true, limit)`。第二个参数标识合成数据。上限由宿主按工作量指定，同时限制宿主查询为上限加一行，超量时拒绝整批。
2. 在统一运行入口调用 `window.begin(local_id)`，有观察器时沿用 F1 的 `observe` 与 `finish`。标识须在该范围内唯一且不超过 256 字节。重复进入只计重复次数。另一次业务尝试需要独立运行标识。
3. 停止向该窗口分配新运行，等已进入的观察结束。按同样范围独立查询每次登记及是否有模型调用证据。用宿主维护任务调用 `window.seal(&inbox, end, period, rows)`，传入窗口结束的 Unix 秒、周期秒数和 `(String, bool)` 迭代器。宿主在本地求交，只输出计数。失败要记录为缺报，不重放业务。空窗口也交付空批，便于区分零使用和没有数据。

### 自动读取

以下示例使用两个专用临时目录。生产接入前需要单独确认来源、保留和授权。目录及上级路径必须由可信用户控制。不要指向业务目录或多个来源共用的目录。

~~~sh
inbox=$(mktemp -d)
reports=$(mktemp -d)
touch "$inbox/enabled"
# 宿主向同一个 inbox 提交每 60 秒一批的合成样本。
python3 examples/sdk-maturity/feedback_pull.py "$inbox" "$reports" \
  --period 60 --slots 10 --poll 5 --sdk 0.10.0 --samples synthetic --prune
~~~

- 程序每 5 秒原子替换 `$reports/report.json`。省略 `--poll` 只运行一次。按当前时间重建最近 10 个已结束窗口，支持迟到补齐和读取进程重启。每个时段只取一个同名文件，同一来源的结果按窗口替换，不能对历次报告求和。超出保留范围无法补回。
- `complete` 只代表窗口齐全。逐个检查 `coverage` 和 `review`。登记覆盖为 matched / registered，有模型证据的登记覆盖为 matched_model / with_model。零分母保持未定义。无登记也无观察为 `idle`，已登记但完全漏采为 `unobserved`，缺失、无效或不可读文件单列。未匹配观察、重复观察和观测缺口需要单独核对。
- 读取器拒绝非私有目录、符号链接、非常规文件、多硬链接、超过 16 KiB 的文件、额外字段、计数矛盾、版本或样本类型不符的批次。报告只含固定类别、计数、版本、窗口与样本类型。用于同机已授权进程间交换，不提供对抗恶意同用户进程的隔离或小样本匿名性。
- **撤回**时停止宿主采集并移走空文件 `enabled`，保留读取进程至报告变为 `disabled`。显式开启 `--prune` 会删除专用目录中已过期的 `window-<秒>.json` 常规文件，撤回时删除该命名空间下所有批次。关闭清理时由宿主自行清理。接收器停止期间不会自动清理，必须按 `through` 和文件时间检查旧报告。重新授权请使用新目录。

## Provider 选路与工具续接

默认检查也会在临时项目中编译 [Rust 探针](../../scripts/protocol-audit/probe.rs)，由[回环服务](../../scripts/protocol-audit/routing.py)对照 Chat Completions、Responses 与 Messages。每种协议分别使用进程内和 MCP 工具，覆盖正常、返回工具结果后遇到 503、显示预览后断流、HTTP 400 和预检拒绝。对照默认关闭重试与最多一次模型重试。自动审批只用于本地合成工具。

输出中 routing off 和 routing once 分别汇总任务数、接纳数、推理请求、工具执行和发现请求次数。再次验证当前源码时，在仓库根目录执行 `bash scripts/protocol-audit/run.sh`。该命令还包括原有 420 组流式事件检查。见[结果与边界](../../docs/iteration/sdk-maturity/issues/011-provider-journey/results.md)。

`explicit off` 和 `explicit once` 额外覆盖已知端点的 Responses 和 Messages，核对全程无发现请求、错误根地址在本地被拒绝。用 `bash scripts/protocol-audit/published.sh` 独立对照 crates.io 上的 0.6.0 和 0.8.0，见[自部署结果](../../docs/iteration/sdk-maintenance/issues/001-explicit-binding/results.md)。

## 长会话补读与资源开销

[独立测量](readback/README.md)直接使用 0.8.0 Rust 包和临时 SQLite 文件。它核对并发写入下的结果归属、换进程补读与过期地址，比较一次取回和逐条查询。用 `--foreground` 可对照同一会话中后台补读对前台接纳、取消和恢复的影响。最大规模约十万条事件。预留内存和磁盘空间，避免与常规构建同时测量。

## 从指南复现

在仓库根目录运行 `bash examples/sdk-maturity/check.sh --guides`。它先完成上述独立验收，再用[文档检查](guides.py)提取 README 的 Python 和 TypeScript、Rust 快速入门与直接绑定、两端预览、三端条件恢复与 Python 补读片段。只对受信任的提交执行此命令。文档代码会在本机编译和运行。

首次调用只允许交付完整文本。截断、空白和 HTTP 400 必须无正文且以失败退出。随后三端轮流检查和继续同一个 SQLite 会话。核对模型请求计数、不同轮次的输出和过期观察拒绝。HTTP 端点替换为回环服务，凭证使用占位值。默认命令不依赖文档。

## 在仓外复现

在 Orchest 仓库根目录运行以下命令。用同一个提交重跑所有用例，避免测试和被测包同时变化。只导出验收所需的示例和测试。没有 SDK 实现、产品源码或 Git 工作树。可在首次运行时保存打印的提交，后续通过环境变量 `SDK_REF` 指定。

~~~bash
set -euo pipefail
ref=$(git rev-parse --verify --end-of-options "${SDK_REF:-HEAD}^{commit}")
work=$(mktemp -d)
printf 'Orchest %s → %s\n' "$ref" "$work"
git archive "$ref" examples/sdk-maturity crates/orchest/tests scripts/protocol-audit |
  tar -x -C "$work"
(
  cd "$work"
  bash examples/sdk-maturity/check.sh
)
~~~

以上命令保留导出目录供复查。检查脚本单独创建并清理临时消费项目。结果仅代表指定正式包。当前源码用 `bash scripts/verify.sh` 检查，开发分支中的变更不会自动进入公开包。

## 单次结构化调用

[Rust](atomic.rs)、[Python](atomic.py) 和 [TypeScript](atomic.ts) 直接调用 `complete`。每端六次请求，均使用相同的本机响应和允许值。检查两件独立的事。

- SDK 能否返回完整的 JSON 对象。合法对象被截断时仍应报告 `atomic_incomplete`。损坏文本或顶层数组应报告 `invalid_json_object`。
- 宿主是否接受结果。示例只接受 `route` 为 `review` 的对象。合法的其他目标会通过 SDK 校验并被调用者拒绝。故障后再次调用可成功。

## 从预览到交付

脚本还会执行 approval_recovery，包括硬退出、写入失败、跨语言审批允许与拒绝。

[同一套受控输入](check.py)分别驱动 [Rust](delivery.rs)、[Python](delivery.py) 和 [TypeScript](delivery.ts)。每端独立请求本机 HTTP 服务。检查首个预览、根结果、交付值、顺序及请求数。九个场景共十一条请求，断流和 503 各多尝试一次。输出中的预览仅用于核对合成文本，实际使用时不要记录业务正文。

| 输入 | 宿主的文本接纳结果 |
|---|---|
| 正常回复、503 后成功、上次失败后再次调用 | 只交付本次最终文本 |
| 已显示 discard 后断流，重试返回 done | 只交付 done |
| 输出 partial 后达到 MaxTokens、仅有空白 | 即使运行已完成，也不交付 |
| 首个片段后取消、HTTP 400、片段后收到损坏的事件 | 保留取消或失败类别，不交付 |

这是要求完整普通文本的策略。用户界面可随时撤回预览。先排空主流，再读根结果，最后交给宿主按业务版本、授权和幂等键接纳。缺失或未识别的结果保持未知。审批等待需要单独处理。示例只验证交付选择，不会写入业务系统，也不保证外部效果恰好发生一次。

[输入回执](../../docs/guide/run-controls.md)用于区分就绪、入队与接纳。断线后需要找回一次执行中的多份回答时，使用[持久结果补读](../../docs/guide/committed-results.md)。需要展示多条消息时，参考[可撤回预览](../message-preview/README.md)。

## 换进程交接维护通知

`check.sh` 还会运行 [Rust 消费者](handoff.rs)与 [Python 对照脚本](handoff.py)。本项使用 Rust SDK 的 `sqlite-session` 和 `atif`，Python 负责模拟宿主和逐项断言。每个用例从独立临时目录开始，数据、工具与模型都在本机。

1. 源进程调用排期工具，提交一份通知计划，归档默认轨迹和仅披露排期结果的轨迹。宿主另存一份可独立授权的排期字段。中断组让一次模拟发送在写入本地文件后退出，留下已派发但没有返回值的调用。
2. 授权后重开原库，按地址核对已提交结果和后续派发。依次比较只取回答、缺失时回查、优先复用宿主记录、优先复用获准轨迹。后两组缺失时也允许回查。每组在新进程和新会话中生成草稿，原库只读。
3. 按用例核对接手模型看到的窗口、请求次数、接纳结果及模拟发送次数。单独检查旧版本材料不能满足当前要求，来源实例不匹配时不读旧档。详情见[对照记录](../../docs/iteration/sdk-maturity/issues/010-evidence-handoff/results.md)。

输出中每个 case 对应四行，末尾按策略汇总。requests 为接手模型请求，lookups 为回查事实正文的尝试，retained 与 archives 分别为宿主记录和归档读取。未发生的计数可省略。input_bytes 只统计传给适配器的消息序列化大小。断言只适合受控验收，业务服务需显式处理授权、版本冲突、存储故障和并发提交。

### 持久化的宿主回执

宿主已有入口请求和运行记录时，可以在请求路径外定时核对，使用独立目录和 `--basis receipts`。适用同一可信用户的本机 POSIX 文件系统。原来的 `--basis sdk` 继续读取 SDK 事件汇总。两种计数可能覆盖同一次运行，不能相加。

1. 为一个实例、入口、授权范围、制品和环境新建专用的 0700 交接与报告目录。核实来源和保存期限，由宿主在交接目录创建空的 `enabled` 普通文件。使用文件状态变更时间之后的第一个完整 UTC 窗口。授权到期时间 `until` 使用 Unix 秒，最多七天。换范围、环境或制品需新授权和新目录。
2. 宿主每次用同一快照重查保留期内的原始请求，按请求时间划分左闭右开窗口，关联登记、原始输入送达、回复落库和当前运行状态。包括零请求窗口。查询失败不发布。只将校验过的数字和布尔值原子替换为 0600 的 `receipts.json`，不传标识、错误或内容。单文件最多 128 KiB、360 个窗口。
3. 同机接收端用相同参数运行。下例保留最近 24 小时，每 5 分钟一个窗口。采集和读取独立调度，轮询间隔应明显短于窗口。运行中的宿主可能稍后才补齐原窗口内的状态。

```sh
python3 examples/sdk-maturity/feedback_pull.py "$inbox" "$reports" \
  --basis receipts --sdk 0.10.0 --samples synthetic --until "$until" \
  --period 300 --slots 288 --poll 30 --prune
```

文件格式见 [HostReceipts](test_feedback_pull.py)。顶层仅含 `schema=1`、三段整数数组 `sdk`、布尔值 `synthetic`、首个纳入窗口的起点 `since`、末窗终点 `through`、`period`、`until` 和连续的 `windows`。每行含终点 `end`、`requests`、`registered`、`delivered`、`replied` 及登记状态的互斥计数 `running/completed/failed/cancelled/unknown`。始终用最新报告替换前一次，不能累加轮询值。

- `complete` 表示当前可见范围的窗口齐备。`totals` 给出覆盖分母，`review` 提示核对差异，包含可能仍在途的请求。回复只证明宿主保存了回复。模型调用、费用和用户接纳需要其他证据。
- `warming` 表示等待首个完整窗口，`missing` 表示无交接文件，`stale` 表示还缺最近的窗口，切窗到下一次发布之间也可能短暂出现。三者都不能按零请求处理。超过保留期的故障无法从本报告判断，应单独检查观察时段与宿主原记录。
- 移除 `enabled` 或到期后，下一轮停止，报告被 `disabled` 替换。仅为允许清理的专用目录使用 `--prune`。若进程提前退出，应由宿主删除遗留文件。此机制依赖可信宿主及本地授权，不能证明来源身份。小窗口仍可能暴露活动时间，不外传。

[实际入口验证和已知边界](../../docs/iteration/sdk-feedback/issues/003-live-receipts/results.md)
