# 0.9.0 候选验收记录

[验收项](spec.md) · [迁移指南](../../../../releases/0.9.0.md) · [反馈接入](../../../../guide/feedback.md)

基于 main 的 ca4a048，组合 #535 的 2212411 与 #539 的 9390924。在 macOS arm64 使用 Rust 1.99.1、Python 3.12、Node 22。只用已提交的产品快照、临时数据库和本地模型响应，没有修改产品仓库、访问生产数据或启用常驻采集。

## 制品

八个 Rust 包通过 `bash scripts/release-publish.sh 0.9.0 --dry-run`，每个包均在上传前停止。演练生成的八个归档与最终源码重新打包的八个归档，逐个与候选包比对，字节完全一致。

- 源码通过 `bash scripts/verify.sh`，包括 Clippy、工作区测试、跨语言恢复与预览回放。Twine 严格校验 wheel 与 sdist，npm 对主包和 macOS arm64 平台包执行本地发布演练。
- 构建输入为候选树 `caff5f68c2bd0dc565aeaf23bccb6560c6274947`。归档构建后修正了仓库示例的 SDK 版本标记，重新运行反馈及指南检查。本次更改的指南、验收记录与反馈示例不进入三端安装包。
- 版本检查覆盖八个 Rust 包、两端绑定、npm 主包及平台依赖。预检时 crates.io、PyPI 和 npm 共 13 个包名均有 0.8.0，均未见 0.9.0。正式发布前要再次核对。
- 在仓库外使用本地镜像，独立 Rust 消费者的八个归档摘要全部匹配。已安装的 wheel 通过 54 项，Node 主包和 macOS 原生包通过 46 项及 3 项 GC 检查。Python 与 Node 各跳过一项可选负载测试。另从 Python 源码包校验锁文件并重建 wheel。使用 Python 3.14 与 Node 22 复验同一批归档，Python 54 项通过，跳过 1 项，跨语言审批、拒绝、结果读回均通过。
- 版本验证依赖真实归档。候选包不上传公开注册表，正式发布需要在合并后的同一提交上重新确认版本、包及平台状态。

## 产品快照

| 产品 | 安装及验证 | 接入限制 |
|---|---|---|
| galac ca5f89b42 | 更新四处直接版本，匹配五个归档。multivac 4 项、服务端 Agent 28 项、项目协作与工具通道 18 项通过 | 仅在副本中给预览测试的 ModelRetry 补 diagnostic 字段。业务封装只返回错误字符串，消费新证据仍需适配 |
| Motif 5d95f36b4 | 将四个 Orchest 路径依赖换成精确版本，Emblem 固定 f0a6493。候选匹配七个归档 | 在 0.8.0 和 0.9.0 都复现三处既有源码问题。两份副本使用相同的对象存储超时判断、整数状态码及 GenStatus 兜底适配后，各通过相同的 45 项 Agent 测试。未适配的源码不能直接编译 |
| Murmur 15550c292 | 更新 server 的三个直接版本，匹配六个候选归档。原有结构化调用测试通过 | galac-voice 0.2.1 仍间接引用五个 0.4.0 协议和提供方依赖，与原锁一致。未验证语音链路升级 |

## 旧会话与反馈

- 使用 0.4.0 至 0.8.0 正式 wheel 写入共 34 组会话。每版覆盖待批、修正、未知、拒绝、取消和策略变化，0.5.0 起另测受管上下文。三端核对升级前后的审批与结果，旧端只读复查。五次未知均保留未决，累计外部效果仍各为一次。拒绝、取消和策略变化共十五组均无外部执行。ATIF 2.0.0 校验 34 对前后轨迹，共 68 份。
- 独立消费者在三个语言端分别检查 9 个运行场景、6 个单次调用场景及会话指南。Rust 观察器标记 0.9.0，与独立安装的 Python 包版本对照。9 次合成根运行中 4 次接纳、2 次不接纳、3 次未判定，另有 2 次模型重试。没有把重试算成新请求。
- 本地回执演练先识别登记缺口与缺报，补齐后重复读取保持 3 个请求、3 个登记、2 个回复、1 个失败。撤权后仅保留 disabled。10 项反馈单测通过。合成演练不能说明生产覆盖率、交付质量或成本。

## 审核与发布边界

本机归档只覆盖 macOS arm64。Linux 与 macOS 的正式构建、测试、仓库令牌和发布审批按发布工作流执行。候选已验证的自动反馈是受控本地采集，部署方还需要配置生产者、授权、保留期限和读取任务。没有自动向 Orchest 上传数据。

## 重跑

按[候选包说明](../../../../../scripts/sdk-candidate/README.md)从干净源码运行，使用新的绝对路径作为输出目录。各项目使用独立的 Cargo 构建目录，防止同时构建本地镜像与源码时复用不兼容的编译结果。

```bash
set -euo pipefail
out="${CANDIDATE_DIR:?new absolute directory}"
scripts/release-check.sh v0.9.0
scripts/sdk-release-check.sh sdk-v0.9.0
bash scripts/verify.sh
bash scripts/sdk-candidate/build.sh "$out" 0.9.0
python3 scripts/sdk-candidate/registry.py "$out"
bash scripts/sdk-candidate/install.sh "$out"
bash scripts/sdk-candidate/rust.sh "$out"
ATIF_PYTHON="${ATIF_PYTHON:?atif 2.0.0}" bash scripts/sdk-candidate/upgrade.sh "$out"
ORCHEST_CANDIDATE_DIR="$out" bash examples/sdk-maturity/check.sh --guides
bash scripts/sdk-candidate/host.sh "$out" "${GALAC:?committed checkout}" ca5f89b42adcf1b72213569832f7f26023fd5996
(cd "$out/source" && bash scripts/release-publish.sh 0.9.0 --dry-run)
```

正式发布前先完成 #535、#539 和发版变更的评审及合并，复查 Linux x64、Linux arm64、macOS arm64 的安装测试。等待正式发布授权后再创建同提交的 Rust 与 SDK 标签。
