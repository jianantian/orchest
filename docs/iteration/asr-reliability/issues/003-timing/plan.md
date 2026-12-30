# P1 ASR 转写附带可选的语音时间信息

1. 阅读本目录 spec.md、ADR-0006、orchest-protocol/src/descriptor.rs、provider-core 的能力表和两个分段映射器。
2. 在 asr/aliyun.rs 和 asr/volcengine.rs 将上游偏移关联到快照，补齐能力目录和使用示例。
3. 对照遗漏、零和修订偏移，验证 segment_id 不变及重放不重复发出时间。运行 scripts/verify.sh。
