# 火山引擎新版实时语音识别

选择 `provider="volcengine"` 和 `model="seed-asr-realtime-2.0"`。SDK 自动连接
`wss://openspeech.bytedance.com/api/v3/speech-to-text/realtime`，用 `X-Api-Key` 鉴权。
迁移时去掉旧版的自定义 URL。省略模型仍选择原来的二进制协议 `bigmodel`。

Python 和 Node 默认从 `VOLCENGINE_ASR_API_KEY` 读取密钥。下面的示例复用已有的
`VOLCENGINE_API_KEY`。输入为 16 kHz 单声道 PCM 16 位小端音频，也可以使用
`wav`、`mp3` 或 `ogg`。传入实际采样率，手动分句的 WAV 需要 PCM 16 位编码。

## Python 手动分句

```python
from orchest import start_asr_stream

async def recognize(chunks):
    stream = await start_asr_stream(
        provider="volcengine", model="seed-asr-realtime-2.0",
        api_key_env="VOLCENGINE_API_KEY", format="pcm", sample_rate=16000,
        options={"delay": "medium", "keywords": ["Orchest"],
                 "require_capabilities": ["client_finalize", "words"]},
        on_event=print,
    )
    async for audio, end_of_sentence in chunks:
        await stream.send_audio(audio)
        if end_of_sentence:
            await stream.finalize()
    stream.finish()
    await stream.wait()
```

默认手动分句。每次 `finalize()` 后仍能发音频。当前句不足 300 ms 时服务端保留音频，
通过 `operation="finalize"` 的非致命错误通知客户端，继续上传后可再次提交。
长语音建议每 20–30 秒在自然停顿处提交一次。结束输入用 `finish()`，再等待
`wait()`，服务端会处理未提交的有效尾音。

## Node 服务端 VAD

```js
const { startAsrStream } = require("orchest-sdk");

async function recognize(chunks) {
  const stream = await startAsrStream({
    provider: "volcengine", model: "seed-asr-realtime-2.0",
    apiKeyEnv: "VOLCENGINE_API_KEY", format: "pcm", sampleRate: 16000,
    options: {
      turn_detection: { type: "server_vad", silence_duration_ms: 800 },
      extension: { request: { show_words_timestamps: true, show_volume: true } },
    },
  }, console.log);
  for await (const audio of chunks) await stream.sendAudio(audio);
  stream.finish();
  await stream.wait();
}
```

静音阈值为 100–5000 ms。VAD 下调用 `finalize()` 会收到非致命错误，客户端不会发送
提交帧。语音开始、停止通过 `extras.data.type` 返回。按 `segment_id` 替换临时文本
`draft`，最终文本 `stable` 为完整快照，随后收到 `turn`。字词时间戳和说话人信息
分别在 `extras.data.words` 和 `extras.data.extension.segments` 中。

## 共用选项

Rust 在 `StreamingTranscribeRequest.options` 中设置相同的字段，并通过
`sample_rate` 指定采样率，默认 16000。Python 和 Node 通过顶层采样率参数传入。

- `delay` 可选 `low`、`medium`、`high`，默认 `high`。低延迟档不支持说话人分离、图片上下文、地图和音乐辅助。
- `keywords` 接受热词字符串数组。SDK 的 `context` 接受角色和文本，原生图文上下文可传入 `extension.request.context`，二者选一。
- `extension.request` 透传火山的识别参数，包括标点、顺滑、语料和属性检测。音量、情绪、性别和年龄检测仅支持 VAD。
- `require_capabilities` 中的 `words` 和 `speaker` 会开启相应开关。`server_endpointing` 或 `speech_started` 会启用 VAD，不能与 `client_finalize` 同时要求。

参见[火山引擎实时语音接入指南](https://docs.volcengine.com/docs/doubao-voice/realtime-voice-access-guide?lang=zh)。
