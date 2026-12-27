# P0.2 · 候选制品验收与 galac 升级说明

2026-12-27 · [#473](https://github.com/jianantian/orchest/issues/473) · [路线图](prd.md) · [制品使用说明](../../../scripts/sdk-candidate/README.md)

**本机验收通过，可交给 galac 做候选接入。** 正式注册表版本仍按独立发布流程确定。本轮未发布，未修改 galac 的仓库或用户会话。galac 实际使用的默认路径与 SDK 独立消费者显式开启的受管路径分别验收。

## 制品与来源

- 基于主线 `794f1f9` 和 P0.1 `c5cb897`。选择性纳入 `39c5cc5` 和 `aeac457` 的上下文修复及相关回归，包括证据撤销后仍可恢复已接纳会话。未纳入实验适配器、评测数据和判断模型目录变更。
- 候选构建输入树为 `3c1ff357650e2aa76bf747bd938bb7371152a9aa`。在独立副本改版本，原工作区版本保持不变。交付文件为 `orchest-0.5.0-rc.1-darwin-arm64.tar.gz`，SHA-256 为 `67884965da1a0e03e962526bb9aef2d907b790d6d67165451a388ad381f14fdb`。摘要只适用于本次归档。包内 SHA256SUMS 覆盖 8 个 crate、1 个 abi3 wheel、npm 主包和 darwin-arm64 原生包。
- Cargo 1.99.1、macOS arm64、Python 3.12、Node 22。Rust 采用 Cargo 生成的索引和归档，在临时本地注册表中解析。常规依赖沿用已有缓存。未使用 path 或 patch 覆盖。解压交付件后独立重建注册表，校验和、galac 锁文件和依赖树与测试一致。公开仓库实际下载仍须另验。
- Python 旧库由 PyPI 的 orchest-py 0.4.0 创建。候选 wheel 的 PEP 440 版本为 0.5.0rc1。npm 和 Rust 使用 0.5.0-rc.1。模型交互使用回环协议服务和确定性适配器。

## galac 的改动和结果

在 galac `102e928e9` 的独立归档副本中，只改 `crates/galac-server/Cargo.toml` 里的三个精确版本和 Cargo.lock。保留原有功能选择。

```toml
orchest = { version = "=0.5.0-rc.1" }
orchest-provider = { version = "=0.5.0-rc.1", features = ["llm"] }
orchest-protocol = "=0.5.0-rc.1"
```

锁文件只变更这三项及 orchest-provider-core、orchest-provider-http 的版本与摘要，五份摘要逐一匹配候选归档。宿主无源码改动。未开启 SDK 的 sqlite-session 或受管上下文。galac 自有 SQLite 测试不等于宿主已采用 Orchest 的 Session 存储。

| 验收范围 | 结果 |
|---|---|
| galac-server 的 agents 模块 | 24 通过。覆盖真实引擎工具授权、取消与终态、提前断流保留未知、重启和用量缺失 |
| galac-server 的 v116_agents 及项目记忆共享 | 18 通过。包括隔离子代理、授权变化、归档恢复，以及产品通道和 Orchest 工具读取相同项目记忆 |
| 外部 Rust 消费者 | 8 个归档来源和摘要全部匹配。恢复 5、路由 4、发现 7、模型协议 16、MCP 5 项通过。另显式执行 2 项跨语言恢复，均通过。两个付费在线模型测试未运行 |
| 安装后的 Python 和 npm 包 | 严格类型检查通过。Python 52、Node 44、GC 3 项通过。两端各跳过一个可选 TTS 性能测试 |
| 工作区 | verify.sh 通过，含格式、Clippy、事件和生成声明检查。测试覆盖 Fork 完整消息组、显式绑定、Qwen4 思考模式及显式上限。未验证在线厂商行为 |

galac 集成测试二进制链接时出现 macOS 大型 unwind 表警告，测试进程正常结束。只执行上述宿主测试集。未覆盖其他系统、生产业务、长时间运行或全部宿主用例。

## 旧会话升级

每行独立建库，旧版进程退出后，候选 Rust、Node、Python 分别检查相同的审批和观察位置。由候选 Python 接管，三端再次逐字段比对。每行再提交一次旧观察位置，均返回 `session_stale_observation`，没有增加模型或工具调用。

| 旧库状态与恢复操作 | 整个过程的工具执行次数 | 结果 |
|---|---:|---|
| 首次派发前等待，升级后批准 | 1 | 结果已记录 |
| 等待期间已有可靠更正 | 1 | 同 ID 重交回执相同，更正只进入一次模型请求 |
| 工具写入并刷盘，返回前进程退出 | 1，全部发生在旧版 | 候选没有重发，返回 TOOL_OUTCOME_UNKNOWN，审批保持 unknown |
| 等待后拒绝 | 0 | APPROVAL_DENIED |
| 等待后取消 | 0 | APPROVAL_CANCELLED |
| 批准后用新策略版本接管 | 0 | APPROVAL_INVALIDATED |

**接入时要分清运行完成、审批流程关闭和外部动作成功。** 测试模型收到工具错误后仍可正常结束。拒绝、取消和失效也能形成 settled 记录。宿主应对照工具结果与外部操作身份，unknown 留给业务核对。禁止根据 run_completed 或 settled 直接判定写入成功。

## 上下文生命周期

1. 默认关闭。旧库按原策略恢复。显式开启后同版可信读取可从 10 份正文变成 1 份正文和 9 个回执。恢复时重建请求，原日志仍有 10 份正文。
2. 冲突版本、局部过期的依赖、缺失当前证据和失去原文的回执不得充当有效事实。不同范围的独立证据及明确固定的历史版本保留。
3. 模型返回前、响应 Hook 后和慢消费者腾出队列位置时重新检查有效性。撤权或取消后不再转发未交付的内容，不接受被撤销的答案或工具请求。已发生的已知用量计一次，已送出的内容不能撤回。
4. 在候选归档中，Rust 发起，Python 决定，Node 接管。普通和受管会话都能继续。缺失授权和拒绝授予历史读取权限时使用失败路径，工具执行零次。另有核心测试覆盖撤销诊断证据后业务会话仍可恢复。

## 操作顺序

先停写、备份一致的 SQLite 与审批目录，检查未决操作和接管位置。先升级全部读写端，以原配置继续旧会话，再在独立新会话显式启用受管上下文。按[上下文指南](../../guide/context-management.md)逐次重新授权。旧版不能检查 context-v1 标记。回退时隔离受管数据，先核对外部动作，避免把备份重放当成业务回滚。

正式发版前还需 Linux x64、Linux arm64 及语言版本矩阵、正式版本号与发布审查。发布后从三个注册表重新安装，复跑消费端、旧库和 galac 测试，检查锁文件来源。不要把本地镜像或临时锁文件带入生产。

## 复验

在独立候选分支运行，准备 Rust 与 galac 锁定的依赖缓存、Python 3.12、uv、Node 和 npm。离线镜像使用 Cargo 1.99 的 sparse 缓存及打包索引布局。若 Cargo 改变格式应重新验证镜像工具。构建允许安装依赖，测试不需要模型密钥。

```bash
set -euo pipefail
out="$(mktemp -d)/candidate"
tools=scripts/sdk-candidate
./scripts/verify.sh
"$tools/build.sh" "$out"
python3 "$tools/registry.py" "$out"
"$tools/install.sh" "$out"
"$tools/rust.sh" "$out"
"$tools/upgrade.sh" "$out"
"$tools/host.sh" "$out" /path/to/galac
"$tools/bundle.sh" "$out"
```
