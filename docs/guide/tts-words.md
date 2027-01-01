# 双工 TTS 词级时间戳

在双工请求的 `options` 中加入 `{"require_capabilities":["words"]}`。默认关闭。
Rust 使用 `TtsDuplexRequest.options` 和 `StreamEvent::TtsWords`。Python 和 Node 示例中的
`config` 包含原有的厂商、模型、音色、凭证和音频格式配置。

```python
stream = await start_tts_duplex(**config, options={"require_capabilities": ["words"]})
async with stream:
    await stream.append("春天来了。")
    await stream.close()
    async for event in stream:
        if event["kind"] == "words":
            print(event["context_id"], event["audio_start_sequence"], event["words"])
```

```typescript
const stream = await startTtsDuplex({ ...config, options: { require_capabilities: ["words"] } });
await stream.append("春天来了。");
await stream.close();
for await (const event of stream) {
  if (event.kind === "words") console.log(event.context_id, event.audio_start_sequence, event.words);
}
```

## 时间基准

每个词包含 `text`、`start_ms` 和 `end_ms`，保留毫秒小数。分词和标点由厂商决定，中文可能逐字返回。
记录音频事件 `sequence` 对应的播放起点。将 `audio_start_sequence` 指向的音频起点加上词的偏移即可定位。
例如第二句从第 60 块音频开始，该块在 1800 ms 开始播放，词的 `start_ms` 为 42.5，
则该词在 1842.5 ms 开始。不要用收到字幕时的播放位置计时，也不要用压缩音频字节数推算时长。

`context_id` 对应当前合成上下文。Flush 排空期间返回的事件带 `flush_id`，其他时间该字段为空。
Cancel 排空时丢弃迟到的音频和词。应用还应清理本地已缓冲的对应上下文。
SDK 只转发原生时间，厂商未返回时不估算。单次合成、完整文本单向流和未知模型拒绝该能力请求。

## 实测范围

| 双工接口 | 验收配置 | 时间来源和起点 |
| --- | --- | --- |
| 阿里云 CosyVoice v2 | longxiaochun_v2 | sentence-end 的 words，毫秒，相对当前任务 |
| 火山引擎 Seed TTS 2.0 | zh_female_vv_uranus_bigtts | 事件 364 的 words，秒转毫秒，相对当前会话 |
| MiniMax 中国区 | speech-2.8-hd 和 speech-2.8-turbo，male-qn-qingse | data.subtitle.timestamped_words，毫秒，每句重新计时 |

### MiniMax 验证记录

2026-12-24 在 api.minimaxi.com 对两个模型分别验证。使用 PCM 和短句，
在请求顶层（WebSocket 为 task_start）设置 `subtitle_enable: true` 和 `subtitle_type`。

| 接口 | word | word_streaming |
| --- | --- | --- |
| /ws/v1/t2a_v2_bidi | 每句返回词表 | 多次返回累计词表 |
| /ws/v1/t2a_v2 | 返回词表 | 多次返回累计词表 |
| /v1/t2a_v2 流式 | 返回词表 | 多次返回累计词表 |
| /v1/t2a_v2 非流式 | 返回 subtitle_file 链接 | 未测 |

[HTTP API](https://platform.minimax.cn/docs/api-reference/speech-t2a-http) 明确描述了字幕参数。
[双工](https://platform.minimax.cn/docs/api-reference/speech-t2a-websocket-bidi)和
[普通 WebSocket](https://platform.minimax.io/docs/api-reference/speech-t2a-websocket)
的字幕行为依据上述实测，其他区域、模型或音色未经验证。
Orchest 双工选用 word，避免重复累计词表。字幕可能随非末尾音频帧到达。
原始接口的其他模式仅用于验证厂商能力。

离线运行 `cargo test -p orchest-provider-stream --lib tts::duplex`。
设置 MINIMAX_API_KEY 后可用 `cargo test -p orchest-provider-stream --lib live_minimax -- --ignored --nocapture`
重新实测两个模型，会产生合成费用。
