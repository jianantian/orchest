# 流式 ASR 可靠性

Murmur 的每组十条录音暴露了尾延迟波动，尚不能定位供应商或宿主责任。目标是让调用方能结束无响应的会话并分开测量本地耗时和音频偏移。只改 Orchest，不设业务阈值、不重试、不改变供应商参数。

按顺序实施 [#566](issues/001-lifecycle/spec.md)、[#567](issues/002-diagnostics/spec.md)、[#568](issues/003-timing/spec.md)、[#569](issues/004-segments/spec.md)。六条内置 ASR 流路径共用 options.orchest_stream，独立支持 startup_timeout_ms、finish_timeout_ms、diagnostics、timing。沿用 extras。未开启时不增加诊断或时间事件。收尾从驱动读完输入开始，不含排队。启动从调用到返回句柄，具体握手以各协议为准。取消与正常结束分离。

验收使用虚拟时钟、离线帧回放、已安装绑定及工作区检查。实际供应商延迟改进不属于本轮验收。

## 验收记录

[PR #570](https://github.com/jianantian/orchest/pull/570) 合入 main，合并提交 38b01e1 与验收提交 1ffe12f 文件树一致。配置和事件顺序见[使用指南](../../../guide/asr-reliability.md)。

- 本地 macOS ARM64 运行 `./scripts/verify.sh`，Rust 工作区 1,701 项通过、19 项忽略。格式、Clippy、类型检查和跨语言恢复通过。
- Python 3.12 和 3.14 分别通过 57 项、跳过 1 项。Node 22 通过 49 项、跳过 1 项，另有 3 项 GC 测试通过。3.14 复验使用 `scripts/verify-sdk.sh`。本地 WSS 夹具覆盖取消、超时、诊断、偏移、空定稿和重复定稿。
- 合并时 [Rust CI 和 MSRV](https://github.com/jianantian/orchest/actions/runs/52813419406) 通过。[SDK 工作流](https://github.com/jianantian/orchest/actions/runs/52813420292) 的 Linux x64、ARM64 和源码包构建通过。macOS 构建排队，依赖它的四组安装测试尚未启动，本次采用本地 macOS 验收。
- 未复测 Murmur 真机录音，不据此推断线上延迟变化。本轮未发版。
