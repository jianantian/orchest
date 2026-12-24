# Plan

1. 对照火山实时语音识别接入指南、ADR-0006 和现有 asr/volcengine.rs。
2. 在 stream 的 asr 模块实现新协议，在 lib.rs 和 catalog/asr.rs 注册。
3. 添加分句、错误、计量、模型选择测试，更新指南和两个 changelog。
4. 运行工作区检查，用合成 PCM 验证两种模式。
