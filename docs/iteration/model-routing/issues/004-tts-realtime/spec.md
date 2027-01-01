# 004 接通 TTS 和 Rust Realtime

## 背景

合成与实时会话共享服务分派边界，但会话生命周期不同。

## 目标与范围

接通 TTS 和 Rust Realtime。以[详细设计](../../design.md)为边界，不在 SDK 引入模型选型策略。

Rust Realtime 连接可用 options.ca_cert_pem 指定额外信任根。close 结束本会话输入，保留输出到服务端结束；重复关闭安全。

## 验收条件

- [x] TtsOptions 接受包含斜杠的部署名，保持原值。
- [x] 覆盖一次、音频流、双工和全双工的操作差异。测试 model、voice、speaker、resource 与必需能力。未知值不能自动继承其他模型的 words、flush 或价格。
- [x] 从公开 API 启动 A，切到 B，再结束 A。核对握手、启动帧、音频、事件与各自的计量。
- [x] 对比首个音频事件延迟和持续流的路由解析次数。
- [x] 两个并发会话使用不同模型时，初始请求各自携带指定 ID，取消其中一个不影响另一个。
