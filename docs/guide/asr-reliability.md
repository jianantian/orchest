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
