# 阿里云 Qwen Audio 3.1 语音识别

本页适用于 0.11.0 起包含 [#561](https://github.com/jianantian/orchest/issues/561) 和 [#562](https://github.com/jianantian/orchest/issues/562) 的版本。0.10.0 可以显式传入模型名，但没有下述新增目录项和错误详情。

| 使用场景 | 模型名 | 调用方式 |
|---|---|---|
| 连续字幕、会议 | `qwen-audio-3.1-asr-flash-streaming` | 流式，默认模型 |
| 语音输入、语音消息 | `qwen-audio-3.1-asr-flash-message` | 流式，16 kHz，默认只给定稿 |
| 已录制的短音频 | `qwen-audio-3.1-asr-flash` | `transcribe`，显式选择。原有同步默认仍为 3.0 |

## 选择请求参数

使用 `options` 设置本次识别。下表列出阿里云文档中的常用配置。取值范围、组合和模型支持情况由服务端决定。新参数可以直接放入 `options`。

Rust 可通过 `descriptor().supports_asr(...)` 查询能力。三种语言都可以在 `options.require_capabilities` 中传入下表的参数名数组。该数组用于请求前检查，不会发送给服务端，也不会打开任何开关。

| 范围 | 参数 | 取值与行为 |
|---|---|---|
| 全部 | `vocabulary` | 词到整数权重的映射。普通词 1–5，超级热词 50，最多 50 个超级热词 |
| 全部 | `vocabulary_id` | 预先创建的词表 ID，非空字符串 |
| 全部 | `context` | 以 user 开始，交替传入 user、assistant，最多 5 轮，每轮合计不超过 400 个字符，末轮可只有 user |
| 全部 | `language_hints` | 1–4 个非空语种代码。自动识别时省略该字段和顶层 `language`。单语可只传顶层 `language` |
| 两个流式模型 | `vad_model` | 手持输入选 `near_meeting_16k`，远场选 `far_field_meeting_16k` |
| 两个流式模型 | `max_sentence_silence` | 200–6000 ms 整数。默认 800 ms，增大可能延长定稿等待 |
| 两个流式模型 | `speech_noise_threshold` | −1.0 到 1.0。提高阈值可能丢失较弱的语音 |
| 仅 Message | `intermediate_result_enabled` | 开启草稿预览，默认关闭 |
| 仅 Message | `disfluency_removal_enabled` | 开启定稿润色，默认关闭。最终文本可能改写草稿 |

同时传入 `language` 和 `options.language_hints` 时，显式的 `language_hints` 优先。SDK 仅在缺少该字段时把单语快捷参数转换为数组。未列入目录的能力也可以直接尝试。若主动设置 `require_capabilities`，目录中未声明的能力会在调用前返回 `UnsupportedOption`。

流式上下文只在启动时发送。Rust 将上下文放在 `options.context`，Python 和 TypeScript 的流式接口也可直接传 `context`。SDK 会构造 `input.context`，同步接口则把上下文放在音频消息之前。只传入已获授权的内容。

## 处理服务端错误

SDK 负责构造请求。例如，`options` 需要是对象，简化的 `context` 需要能转换为角色和文本。热词权重、轮数、语言数量、VAD 阈值和润色开关由上游判定。

Rust 的 `ProtocolError`、Python 的 `orchest.ModelError` 和 Node 的 `ProviderError` 都保留统一的错误类别。服务返回错误时，通过 `upstream` 读取详情。

- `code` 和 `message` 对应服务端的错误码和错误原文。
- `body` 保留完整 JSON 对象或文本。同步响应中的 `request_id` 和 WebSocket 失败帧中的 `header.task_id` 可以用于排查。
- HTTP 状态在外层 `status`。会话启动失败从启动调用返回，会话中的任务失败通过错误事件和 SDK 的 `wait()` 返回。

本地错误和没有收到响应的网络错误可能没有 `upstream`。响应体可能含有业务数据，记录日志前请脱敏。

## Rust

启用 `orchest-provider` 的 `asr` feature。在异步调用方中构造请求，传入应用读取的 API key。

```rust
use orchest_protocol::{AsrCapability, AudioFormat, StreamingTranscribeRequest};
use orchest_provider::{asr, ProviderConfig};
use serde_json::json;

let config = ProviderConfig::new("aliyun", "qwen-audio-3.1-asr-flash-message")
    .with_api_key(api_key);
let engine = asr::build(&config, Some("streaming"))?;
assert!(engine.descriptor().supports_asr(AsrCapability::DisfluencyRemovalEnabled));
let session = engine.start_stream(StreamingTranscribeRequest {
    format: AudioFormat::Pcm16Le,
    language: None,
    options: json!({
        "sample_rate": 16000,
        "require_capabilities": ["vocabulary", "disfluency_removal_enabled"],
        "vocabulary": {"Orchest": 5, "Murmur": 5},
        "context": [{"role": "user", "text": "项目周会"}],
        "language_hints": ["zh", "en"],
        "vad_model": "near_meeting_16k",
        "intermediate_result_enabled": true,
        "disfluency_removal_enabled": true
    }),
}).await?;
```

从 `session.input` 发送 `SessionInput::Audio`，并发读取 `session.events`。音频发完后释放全部输入端，继续读取直到 `SessionClosed`。按首次出现的顺序保存各段，同一 `segment_id` 的 Snapshot 整段替换。不要根据 ID 推断时间或排序。

## Python

```python
import asyncio
from pathlib import Path
from orchest import start_asr_stream

async def main():
    stream = await start_asr_stream(
        provider="aliyun", model="qwen-audio-3.1-asr-flash-message",
        api_key_env="DASHSCOPE_API_KEY", format="pcm", sample_rate=16000,
        context=[{"role": "user", "text": "项目周会"}],
        options={
            "language_hints": ["zh", "en"],
            "vocabulary": {"Orchest": 5, "Murmur": 5},
            "vad_model": "near_meeting_16k",
            "intermediate_result_enabled": True,
            "disfluency_removal_enabled": True,
        },
        on_event=lambda event: print(event["text"]) if event["kind"] == "stable" else None,
    )
    pcm = Path("voice.pcm").read_bytes()
    for i in range(0, len(pcm), 3200):
        await stream.send_audio(pcm[i:i + 3200])
        await asyncio.sleep(0.1)
    stream.finish()
    await stream.wait()

asyncio.run(main())
```

## TypeScript

```ts
import { readFile } from "node:fs/promises";
import { setTimeout as sleep } from "node:timers/promises";
import { startAsrStream } from "orchest-sdk";

const stream = await startAsrStream({
  provider: "aliyun", model: "qwen-audio-3.1-asr-flash-message",
  apiKeyEnv: "DASHSCOPE_API_KEY", format: "pcm", sampleRate: 16000,
  context: [{ role: "user", text: "项目周会" }],
  options: {
    language_hints: ["zh", "en"],
    vocabulary: { Orchest: 5, Murmur: 5 },
    vad_model: "near_meeting_16k",
    intermediate_result_enabled: true,
    disfluency_removal_enabled: true,
  },
}, event => {
  if (event.kind === "stable") console.log(event.text);
});
const pcm = await readFile("voice.pcm");
for (let i = 0; i < pcm.length; i += 3200) {
  await stream.sendAudio(pcm.subarray(i, i + 3200));
  await sleep(100);
}
stream.finish();
await stream.wait();
```

示例使用 16 kHz、单声道、16 位小端 PCM。切换到 Streaming 时去掉两个 Message 专属开关及其能力要求。同步识别时仅保留表中标注“全部”的选项。

参考阿里云 [Streaming 客户端事件](https://help.aliyun.com/zh/model-studio/qwen-audio-asr-streaming-client-events)、[Message 客户端事件](https://help.aliyun.com/zh/model-studio/qwen-asr-message-client-events) 和 [同步 HTTP API](https://help.aliyun.com/zh/model-studio/qwen-audio-asr-http-api)。
