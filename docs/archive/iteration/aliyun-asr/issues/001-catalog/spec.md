# feat(asr): 收录 Qwen Audio 3.1 Message 与同步 Flash（P0）

GitHub [#561](https://github.com/jianantian/orchest/issues/561)

## 背景
显式模型名可以调用，但目录缺少 Message 和同步 Flash，调用方无法发现并核对服务类型。

## 目标
在 #560 的分句修复上，补齐阿里云 3.1 ASR 目录及 Message 回归。

## 验收
- [x] 目录可发现 qwen-audio-3.1-asr-flash-message（streaming）和 qwen-audio-3.1-asr-flash（batch），按 ID 构建得到对应模型，服务传反时拒绝。
- [x] 保持现有默认选择、旧模型和计费隔离，不套用 3.0 价格。
- [x] Message 支持仅最终结果和中间结果模式，时间戳修订后同句只提交一次。
