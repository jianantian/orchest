# P0 流式 ASR 启动、收尾超时与取消

1. 阅读本目录 spec.md、ADR-0006、orchest-protocol/src/stream.rs、六条流式 ASR 的 start_stream 和绑定层的 finish/wait。
2. 在 provider-stream/src/asr/control.rs 统一生命周期，给 EventStream 关联取消句柄，经 orchest-py、orchest-node 和对应包装层暴露 cancel()。保留 finalize 的独立语义。
3. 用暂停时钟验证启动及收尾超时，满队列下先释放驱动，检查取消的计量与回调异常。运行 scripts/verify.sh。
