# #447 双工 TTS 真实服务验收

## 背景

0.3.0 的双工测试使用手写帧。真实合成、输出时序和字词时间戳还需要独立证据。

## 目标与范围

在同一条连接里追加固定短句，Flush 后续接，取消正在合成的上下文，合成新句后关闭。先测阿里云、火山引擎，MiniMax 单列跟踪。仅在显式运行时联网。区分厂商字幕与 SDK 词级对齐。

## 阿里云和火山引擎验收标准

- [x] 每家都收到输入关闭前的音频，完成段为可解码的非静音 PCM16LE。
- [x] 验证 Flush 接受与完成、取消确认、上下文隔离、正常关闭和中断路径。
- [x] 逐家核对真实时间戳文本、单调性和音频范围，未证明的统一能力在建连前拒绝。
- [x] 保存脱敏样本，离线复测，记录各家结果和阻塞。
- [ ] #447 剩余工作为 MiniMax 使用相同短句完成真实合成、核对可用字幕和保存回放。

## 实施

1. 使用现有 adapter 和双工驱动发起显式实测，记录脱敏下行与 PCM 长度。
2. 对照官方协议检查原始事件，修复实测暴露的问题，增加离线回放。
3. 回归工作区和能力目录，在本文维护验收矩阵。

## 真实服务验收矩阵

2026-12-22，使用 Rust `Tts::start_duplex_stream` 和同一组普通话短句。每家仅对表中组合下结论。两家均在首次追加后、Flush 之前收到音频。第一段追加第二句后依次收到 FlushAccepted、Flushed。第二段收到首帧后取消，确认后在原连接合成第三段，关闭时收到 ContextEnded、SessionClosed 和流结束。

| 服务与音色 | 第一段音频 / 最后字词结束（ms） | 取消后新段音频 / 最后字词结束（ms） | 原生时间戳 |
| --- | --- | --- | --- |
| [CosyVoice v2](https://help.aliyun.com/zh/model-studio/cosyvoice-client-events) · [longxiaochun_v2](https://help.aliyun.com/zh/model-studio/cosyvoice-voice-list) | 3500 / 3050 | 1490 / 1440 | `word_timestamp_enabled=true`，取 [result-generated](https://help.aliyun.com/zh/model-studio/cosyvoice-server-events) 中的 sentence-end，忽略中间重复快照。时间单位为毫秒。 |
| [火山引擎 seed-tts-2.0](https://docs.volcengine.com/docs/doubao-voice/websocket-bidirectional-streaming-v3?lang=zh) · zh_female_vv_uranus_bigtts | 3608.58 / 3355.04 | 1587.50 / 1505 | `audio_params.enable_subtitle=true`，取事件 364 的 words。秒换算为毫秒，独立处理延迟字幕。1.0 的 enable_timestamp 不适用于这次组合。 |
| [MiniMax 双工](https://platform.minimax.io/docs/api-reference/speech-t2a-websocket-bidi) | 待验 | 待验 | 历史中国端点余额不足，未取得音频。 |

每个完整上下文按 24 kHz 单声道 PCM16LE 解码，要求峰值非零，并逐字节比对服务端音频和 SDK 输出。取消段只比对已交付前缀。火山引擎核对会话 ID。阿里云音频帧本身不带任务 ID，隔离依赖任务结束确认和下一个任务启动，无法从无标识的二进制帧单独鉴别来源。断连与迟到帧通过本地 transport 注入，未主动破坏真实服务连接。

这里验证了厂商返回的字词与输入文本一致、时间单调、结束时间不超过音频长度。没有做人耳逐字听辨或声学强制对齐。SDK 当前没有统一的 TTS 字词事件，能力目录继续保持 `words=false`，`require_capabilities=["words"]` 在建连前返回 `UnsupportedOption`。

## 复测

[回放样本](../../../../../crates/orchest-provider-stream/tests/fixtures/tts) 只保留控制事件、最终字词时间、计量字段和音频长度。重新生成任务 ID，使用不同字节标记三个上下文。离线测试可验证上下文归属及顺序，真实音质和非静音检查只在联网时执行。

```sh
cargo test -p orchest-provider-stream --lib tts::duplex
```

显式实测会产生费用。用环境变量传入 DASHSCOPE_API_KEY 和 VOLCENGINE_API_KEY。若只测一家，将过滤条件改成 live_aliyun 或 live_volcengine。省略 ORCHEST_TTS_CAPTURE_DIR 仍执行验证，不落盘。指定新目录时，验证通过后写入新文件，已有文件不会被覆盖。

```sh
export ORCHEST_TTS_CAPTURE_DIR="$(mktemp -d)"
cargo test -p orchest-provider-stream --lib tts::duplex::tests::recordings::live_ -- --ignored --nocapture
```
