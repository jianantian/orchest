# 流式 ASR 会话控制

适用于包含 #566 的内置流式识别适配器。无需调整旧调用。Rust 的 StreamingTranscribeRequest、Python 的 start_asr_stream 和 Node 的 startAsrStream 均在 options 内接受以下可选配置。示例数字仅用于演示，按业务等待预算选择或省略。

```json
{
  "orchest_stream": {"startup_timeout_ms": 5000, "finish_timeout_ms": 10000},
  "language_hints": ["zh", "en"]
}
```

仅 orchest_stream 是这里的 SDK 控制对象，发送前移除。启动计时覆盖连接到返回句柄的过程，包含阿里云的 task-started。收尾从驱动读到输入结束开始，包含结束帧写入和等待供应商终止，不包含之前排队的音频。省略时不增加期限，已有协议时限仍然生效。超时返回 Timeout，启动失败直接返回，运行期失败通过 fatal error 送达。没有自动重试。

- 正常结束时，Rust 释放所有 input 发送端，Python、Node 调用 finish()。并发消费事件直到终止，绑定端等待 wait()。finalize() 只请求句中定稿。
- 需要中止时，Rust 可提前保存 `let stop = session.events.cancellation_handle();`，在另一任务调用 `if let Some(stop) = stop { stop.cancel(); }`。直接丢弃事件接收端也会释放驱动。Python 和 Node 调用 `stream.cancel()`，仍在运行的会话通过 wait() 报告 cancelled。Python 和 Node 的事件回调抛错会取消会话，wait() 仍抛出原回调异常。取消不保证返回尾句，也不会撤销已发送的音频。

## 分阶段诊断

按需设置 `options.orchest_stream.diagnostics = true`。Rust 读取 `StreamEvent::Extension(CapabilityEventExt::Asr(data))`，Python 和 Node 在回调中检查 `kind == "extras"` 的 data。会话结束时发送一份 type 为 stream_diagnostics 的摘要，正常关闭或致命错误前可读。启动失败没有句柄，直接处理启动错误。没有音频、内容、用户标识或供应商负载。

elapsed_ms 内的值都是相对本次启动的单调毫秒偏移，未发生的阶段省略。

| 字段 | 含义 |
|---|---|
| connected_ms / ready_ms | WebSocket 建连完成 / 驱动就绪。阿里云和火山实时 JSON 等待服务端确认，其他路径为本地就绪 |
| first_audio_ms / last_audio_ms | 首次 / 最近一次音频帧写入成功 |
| input_drained_ms / finish_sent_ms | 读到输入结束 / 结束帧写入成功 |
| first_text_ms / last_commit_ms | 首次转写 / 最近一次定稿进入事件投递阶段 |
| terminal_ms | 驱动观察到终止，包含错误与取消 |

当最后一次定稿晚于结束帧时，二者之差反映收尾期间的定稿等待。terminal_ms 减去 last_commit_ms 可以发现尾句已到、会话尚未关闭的情况。音频发送前的宿主排队、回调耗时应由宿主另测。慢消费者可能对驱动产生背压，以上差值不能单独认定为供应商推理时间。

## 音频时间戳

用 `options.orchest_stream.timing = true` 单独开启。阿里云 run-task 和火山引擎 openspeech 在具有偏移的快照前发送 extras，data 示例为：

```json
{"type":"segment_timing","segment_id":"s7","begin_ms":0,"end_ms":null}
```

按同一会话、同一 segment_id 对应紧随的转写。两端都缺失时没有该事件，缺一端时该端为 null。时间来自音频时间轴，不能直接从单调时钟相减。上游修订时间时继续用原 ID 覆盖。不要从 ID 推断时间。需要预检可查询 AsrCapability::SegmentTiming 或用 options.require_capabilities 指定 segment_timing。该能力表示适配器支持映射，具体帧可能没有偏移。

## 草稿清理

阿里云返回空定稿、明确切换到更大的句子序号或正常结束仍有草稿时，SDK 先发同一 segment_id 的空文本 draft 快照。按段替换为当前内容即可清空预览。该操作不会生成 stable 或 turn。发生致命错误或主动取消时，调用方应清空该会话剩余预览。

已结束的原生句子序号不会重复提交。上游缺失序号时，不能可靠地区分重复定稿与用户连续重复说话，SDK 不根据文本相等或时间偏移猜测。相同文本可以属于两个不同句子。
