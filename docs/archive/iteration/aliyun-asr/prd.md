# 阿里云语音输入与流式分句

面向语音输入和字幕应用，让调用方能发现 3.1 模型、选择受支持的参数，并按段替换草稿。以模型选择、离线请求断言和真实合成语音识别为验收依据。

1. P0 [#560](../../hotfix/2026-12-30/issues/001-asr-segments/spec.md) 固定分句标识，过滤心跳，验证两家服务。
2. P0 [目录与 Message 回归](issues/001-catalog/spec.md) 保留默认模型和旧版本。
3. P1 [参数能力和 SDK 示例](issues/002-options/spec.md) 统一能力查询、请求构造与错误处理。目录只用于发现和显式能力要求，厂商参数规则由服务端决定。

不发布版本，不修改下游代码，不实现动态更新上下文。真实语音上的准确率和延迟对比由下游评测负责。

## 收尾

[PR #563](https://github.com/jianantian/orchest/pull/563) 合并为 `f44f873`，#560、#561、#562 均已关闭。验证提交为 `1a558b3`，本次未发版。

- [Rust CI](https://github.com/jianantian/orchest/actions/runs/52784684200) 通过，含 Ubuntu 上的 Python 和 Node 测试及 MSRV 检查。
- [SDK packages](https://github.com/jianantian/orchest/actions/runs/52784684130) 的 Linux x64、ARM64 与 sdist 构建通过。GitHub 托管的 macOS ARM64 机器容量不足，合并时独立安装测试矩阵尚未运行。
- 本地 macOS ARM64 使用 Python 3.14.8、Node 22.23.4 运行 `PYO3_PYTHON="$(uv python find --offline 3.14)" bash scripts/verify-sdk.sh` 通过。Python 55 项通过、1 项跳过，Node 47 项通过、1 项跳过，GC 3 项通过。类型检查和跨语言恢复通过。
