# P0 流式 ASR 分阶段延迟诊断

1. 阅读本目录 spec.md、ADR-0006、asr/control.rs、各协议发帧和确认路径、orchest/src/bindings/asr.rs。
2. 在 asr/diagnostics.rs 记录本地单调时间。终止前通过现有 ASR 扩展事件交付一次摘要。
3. 用模拟传输验证阶段顺序、故障与成功收尾、默认关闭和隐私边界。运行 scripts/verify.sh。
