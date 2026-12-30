# P1 流式 ASR 分段边界与回放回归

1. 阅读本目录 spec.md、ADR-0006、asr/aliyun.rs、tests/asr_contract.rs 和已安装 SDK 的本地 WSS 测试。
2. 分开维护上游序号和显示 ID，空草稿按快照覆盖。将取消、超时、回放和诊断加入共享 WSS 夹具。
3. 回放空定稿、新句、迟到重发、缺失 ID、心跳和正常终止，验证三端无虚假定稿。运行 scripts/verify.sh。
