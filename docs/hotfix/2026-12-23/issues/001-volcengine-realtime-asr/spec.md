# #452 火山引擎新版实时识别

## Background

火山的实时识别新版使用 JSON WebSocket，原有 bigmodel 使用二进制帧。

## Goal / scope

通过现有 ASR streaming 入口显式选择 seed-asr-realtime-2.0。保留原默认模型和协议。

## Acceptance Criteria

- [x] 仅用 X-Api-Key 建连，收到 session.created 后才传音频。
- [x] 手动模式支持提交、可恢复的提交错误和继续上传。VAD 模式拒绝客户端提交。
- [x] 按 item_id 输出快照，每个完成项至多一次 Turn，保留字词、扩展和累计用量。
- [x] 关闭输入后处理尾句直到 session.closed，异常断开和 session.failed 报错。
- [x] 验证模型选择、选项冲突、离线帧及真实语音，记录实测限制。

## 验收记录

- 使用 16 kHz 单声道合成语音实测。Rust 手动和 VAD 各输出两段，服务端累计时长分别为 6500 和 6100 ms。按服务端报告结算。
- Python 手动模式在 100 ms 提交失败后继续上传，成功提交第一句，关闭时收到第二句。另验证 OGG。
- Node VAD 拒绝客户端提交后仍收到两组语音起止和两段最终结果。另验证手动模式 WAV、MP3、OGG。
- 词时间戳已实测。说话人和其他可选属性依赖服务端，未逐项实测。断线和乱序回执使用离线模拟。
