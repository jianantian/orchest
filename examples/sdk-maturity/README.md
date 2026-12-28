# 独立验收 Orchest SDK

需要 Rust stable、uv、Python 3.12 和 Node 22。在仓库根目录运行检查。

~~~sh
bash examples/sdk-maturity/check.sh
~~~

首次运行需要访问包仓库。临时消费项目同时安装 TypeScript 7.0.2 和 @types/node 26.6.2，不读取仓库根项目的 node_modules。脚本在临时目录安装 0.8.0 并核对版本与 Rust 来源，无需产品库、工作区依赖覆盖、外部模型或密钥。依赖解析遵循当前平台及注册表，比较两次耗时时请另行固定工具链、传递依赖和缓存。

临时项目直接复用[公开接口测试](../../crates/orchest/tests)，方便比较稳定包与仓库行为。

| 任务 | 检查内容 |
|---|---|
| 长任务与恢复 | host_controls 验证接纳、提前取消与未确认。durable_approval 使用仓外工具与模型，验证审批和恢复。committed_results 让 Python、Node 读取 Rust 写入的同一 SQLite，含无效位置和过期地址 |
| 流式对话 | host_completion 区分预览、来源、根输出与宿主接纳 |
| 单次调用 | atomic_completion 检查停止原因、JSON、暂时与永久错误，成功重试后只返回最终结果 |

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
