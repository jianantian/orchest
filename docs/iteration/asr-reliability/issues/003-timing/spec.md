# P1 ASR 转写附带可选的语音时间信息

## 背景
上游时间偏移与本地延迟含义不同，时间偏移可能修订。 见 [Murmur 评测](https://github.com/jianantian/murmur/issues/1#issuecomment-8229636923)。

## 目标和范围
为带有时间数据的阿里云与火山引擎 openspeech 分段提供可选偏移。

## 验收
- [ ] 时间事件关联对应快照，不改变原有事件结构与 ID。
- [ ] 缺失时间不补零，更新起点不分裂草稿。
