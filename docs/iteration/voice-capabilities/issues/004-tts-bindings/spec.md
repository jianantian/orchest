# 004 · Python 与 Node 的语音合成接口

## 背景

两端已对称提供 ASR 调用。Rust 已有 `Tts` 与统一事件流，双工能力在 003 接通，SDK 需要提供一次性、流式和双工访问。

## 目标与范围

让 Python 与 Node 从 provider wall 调用同一套 TTS 能力，透传类型化音频、生命周期、计量及错误。

## 验收标准

- [x] 同一 fixture 在两端都能得到一次性合成结果和整段文本的流式音频，音频在 Python 为字节、Node 为字节数组，带格式信息。
- [x] 双工用例并行追加文本和读取音频，并验证关闭。按 003 能力矩阵验证 Flush、取消旧上下文以及不支持操作的错误。两端暴露相同的上下文标识、已确认的 Flush 标识、计量与错误类别。
- [x] 缺失或不支持的选项由 provider wall 拒绝，绑定转换结果与核心错误一致。关闭或回调异常后的资源释放有测试覆盖。
- [ ] 现有 ASR 与 SDK 0.2 的使用路径通过回归。三平台打包安装通过，指南列出支持矩阵、用量来源和版本对应关系。

## 依赖

001、002、003。

## SDK 接口

Python 提供 `synthesize`、`stream_synthesize` 和 `start_tts_duplex`，Node 对应 `synthesize`、`streamSynthesize` 和 `startTtsDuplex`。三种调用显式选择 provider、音色和音频格式，model 可由 registry 推导。流由异步迭代按需读取，不通过 JSON 搬运音频。双工命令与 Rust 一致，正常 Close 后仍可读取结算。提前退出迭代或离开 Python 异步上下文会清理会话。

## PR #375 回归验收

- Aliyun 和 MiniMax 在启动确认前不发送文本。MiniMax 单段合成保留最后音频帧的用量，并等待任务结束确认。
- 收到部分音频后断连时，SDK 抛出结构化错误，并保留失败结算。上游静默时，提前退出或调用 Abort 仍会释放连接。
- Volcengine 的请求、音频事件和一次性结果使用实际编码；不支持的编码在建连前拒绝。
- MiniMax 双工的 2204 和 2205 作为非致命事件交付，同一会话可继续追加文本。
