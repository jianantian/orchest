# feat(asr): 声明 Qwen Audio 3.1 能力并透传参数和错误，补齐 SDK 示例（P1）

GitHub [#562](https://github.com/jianantian/orchest/issues/562)

## 背景
调用方目前需要猜测可用参数。单语 language 还会覆盖多语种提示，导致评测配置和线上请求不同。

## 目标
通过现有 ASR 能力查询和 require_capabilities 暴露模型差异，统一请求映射和错误传递。普通参数由服务端判定，只有调用方明确要求的能力才按目录检查。

## 验收
- [x] 三个 3.1 模型支持即时热词、词表 ID、上下文、多语种提示，两个流式模型支持 VAD 调节，Message 可开启中间结果与润色。静态目录和运行时描述一致。
- [x] 热词、语种、上下文长度、VAD 范围及新开关不受本地参数表限制。显式 language_hints 优先，language 作为缺省值。
- [x] 同步 HTTP、WebSocket 握手和识别任务失败时，保留服务端错误码、消息和响应体，跨语言验证上游错误。
- [x] Rust、Python、TypeScript 指南提供示例，区分自动识别、多语种、近场和润色。真实合成音频验证三种模型，运行仓库门禁。
- [x] 保持 SDK 绑定只做转换。动态 continue-task 不在本轮范围。

## 联调记录

2026-12-30 通过本地工作区的 `orchest-provider`（`asr` feature）和 `orchest-protocol` 调用 DashScope。用 macOS Tingting 合成“明天早上一起去公园散步”，同步请求使用 WAV，两个流式模型按 100 ms 发送单声道 16 kHz PCM16LE。使用同一段音频验证[请求与事件结果](live.log)。

- 三个模型均传入中英语种提示、即时热词和 user 上下文。同步 Flash 返回“明天早上一起去公园散步。”。
- 流式请求使用近场 VAD、1500 ms 静音阈值和 0.1 噪声阈值。Streaming 产生 4 条草稿。
- Message 打开润色。关闭预览时没有草稿，开启预览时产生 8 条草稿。三次流式请求各有一次提交、一次对应的 EndOfSpeech 和一次 SessionClosed，定稿均与同步结果相同。
- 这组样本只验证接入与事件契约。真机 CER、延迟和润色效果由 [Murmur #1](https://github.com/jianantian/murmur/issues/1) 跟踪。逐请求配置由 [galac-voice #7](https://github.com/jianantian/galac-voice/issues/7) 跟踪。

本地 `./scripts/verify.sh` 通过，覆盖格式、Clippy、工作区测试、安装包测试、跨语言恢复和消息预览。另将[指南](../../../../../guide/aliyun-asr.md)的 Rust 片段置于异步函数内编译检查，并用同一段合成 PCM 运行安装后的 Python 包和本地编译的 Node 扩展。两个示例均输出“明天早上一起去公园散步。”。

## 错误透传复验

未指定 `require_capabilities` 时，以未登记且不存在的模型名调用 DashScope。同步请求收到 HTTP 404，保留 `code`、`message` 和 `request_id`。流式请求收到 `task-failed`，保留 `InvalidParameter`、`Model not exist.` 和包含 `task_id` 的完整帧。Python 和 Node 安装包测试使用本地 HTTP 服务验证服务端返回的 JSON 字段，包括未知扩展字段。Rust 测试覆盖握手拒绝、任务启动前后失败和非 JSON 文本。
