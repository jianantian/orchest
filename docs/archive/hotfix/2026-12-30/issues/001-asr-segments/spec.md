# [#560](https://github.com/jianantian/orchest/issues/560) 流式分句标识

## 背景

DashScope 会在一句内修正 begin_time，导致旧草稿无法被最终文本替换。
火山引擎的 [ASR 协议](../../../../../external/volceengine/asr.md) 仅定义 start_time 为毫秒偏移，未保证固定。本次联调观察到首帧省略 start_time，下一帧补为 40 ms，旧映射器会把这两帧拆成 utt0 和 utt40。

## 目标与实施步骤

1. 在 aliyun.rs 遵循[服务端协议](../../../../../external/aliyun/asr/realtime/server-event.md)，跳过心跳包，优先采用原生 sentence_id，缺失时使用本地序号。
2. 在 volcengine.rs 按顺序匹配未完成分句，保留已完成分句的重发去重。single 只返回增量，full 可重发历史。
3. 回放漂移序列，验证消费端覆盖和真实流式识别。

## 验收

- [x] 首次输出后锁定标识直到句末。原生序号缺失或迟到不拆段，心跳包不产生事件且不推进序号。
- [x] 时间戳前进、回退或缺失时，同句草稿、提交和 EndOfSpeech 共用标识，相邻同时间戳的句子分别提交。
- [x] 按标识覆盖 Snapshot 后文本准确且无残留草稿。
- [x] 三条连续合成语音通过 DashScope 默认模型验证。
- [x] 火山引擎模拟漂移不拆段，重放已提交分句不重复发出事件。
- [x] 格式、Clippy 和流式提供方测试通过。

## 联调记录

2026-12-30 使用 macOS Tingting 合成三条普通话语音，每条后接 1.5 秒静音。
在同一个 `qwen-audio-3.1-asr-flash-streaming` 会话中以 100 ms 为一帧，按实时速度发送 16 kHz 单声道 PCM16LE。

[StreamEvent 轨迹](dashscope.log) 中，s1、s2、s3 分别收到 6、5、5 次草稿更新，各自提交一次，紧接同标识的 EndOfSpeech。
wire 行依次记录 sentence_id、heartbeat、begin_time、sentence_end 和文本。此次未返回 heartbeat 字段，心跳分支由单元测试覆盖。首句起点从 0 变到 120、160 ms，sentence_id 保持为 1。
按标识覆盖后没有遗留草稿，拼接结果如下。

> 今天下午3点记得去图书馆还书。周末约了林医生复查牙齿。明天早上一起去公园散步。

火山引擎 `bigmodel_async` 使用相同音频，返回两个分句。[联调记录](volcengine.log) 中的 wire 行依次为起点、终点、是否定稿和文本，null 表示未提供起点。
“今天”未提供起点，反序列化时默认为 0，“今天下午”起点为 40 ms，两者与首句定稿共用 utt0。第二段起点为 5092 ms，使用 utt1。两个分句各收到一次 EndOfSpeech。
