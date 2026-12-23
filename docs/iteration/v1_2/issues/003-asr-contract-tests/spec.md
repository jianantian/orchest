# 003 · 方言无关的 ASR 契约测试

GitHub issue: #344

## Background

方言测试各写各的，没有一套断言保证它们对外行为一致。语音 V3 一接聚合 provider，不一致会被放大，所以契约要先用测试钉住。

## Goal

一套方言无关的断言，用录制的 WebSocket fixture 对五个流式 ASR 方言各跑一遍，离线运行。

## Acceptance Criteria

- [x] 断言集：同段 Draft 全是 Snapshot；Stable 之后不再有同段 Draft；每个 Turn 指向一个已出现的 Stable；每个 Stable 都被某个 Turn 结束；Finalize 之后恰好一个结果：一个 Turn，或一个 `operation = "finalize"` 的非致命错误，且会话仍可继续收发；`client_finalize = false` 的方言只能是 `UnsupportedOption`，`true` 的方言在正常 fixture 下必须是 Turn。
- [ ] 五个方言各有至少一份录制 fixture（同一段录音），测试在无网络下通过。（未完成：阿里云、火山引擎、Deepgram、ElevenLabs 已完成，Soniox 待录制。）
- [x] 有录制脚本：给定 key 与录音，重新生成 fixture；fixture 中不含 key 与可识别的个人信息。
- [x] CI 跑契约测试。

## Blocked by

002。

## Notes

- 录 fixture 需要 owner 提供五个方言的 key；缺 key 的方言先用手写 fixture，并在 PRD 风险里标注。

## #353 真实服务回放

- [ ] 保留五组手写边界用例。各方言另存真实下行，使用同一份 16 kHz 单声道 PCM16LE 和相同的两句话。CI 核对来源、PCM 摘要、字节数和 Finalize 位置，逐个跑真实会话循环。
- [x] 两轮文本只忽略大小写、标点和空白差异。第一句后发一次 Finalize，继续输入第二句并收到第二个有文本的 Turn。按能力检查回执，正常录制不豁免超时或错误。
- [x] 录制工具校验音频、限制等待时间，拒绝不完整会话、未解码帧或未脱敏数据。候选文件先通过离线回放再原子替换。密钥只从环境读取。
- [x] 火山引擎仅含 result.additions 的启动帧不产出转写或错误，后续有效语音正常处理。错误类型的 text 仍应拒绝。
- [x] 首段省略 start_time 时保留零起点，后续显式时间段独立收束。

### 2026-12-23 实测

- Deepgram `nova-3` 和 ElevenLabs `scribe-v2-realtime` 使用相同的 6.5 秒合成音频。两者在 1300 ms 的 Finalize 后均返回首句 Turn，继续输入后收到第二句 Turn，录制文件通过离线契约测试。
- Soniox `stt-rt-v5` 返回数字错误码 402，提示组织余额耗尽。修复前解析器要求字符串错误码，对外只报 ProviderStreamError。没有生成成功样本，充值后仍需复测。

### #353 Soniox 错误回归

- [x] 整数和字符串错误码均保留上游码与原因。缺失或 null 仍按正常消息处理，其他类型继续报解析错误。
- [x] 有待处理的 Finalize 时，每次请求先收到携带相同上游详情的非致命回执，最后只发一次致命错误，不生成成功关闭事件。
