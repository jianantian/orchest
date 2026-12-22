# 从 0.2.0 升级到 0.3.0

Rust、Python 和 Node 统一使用 `0.3.0`。使用 RC.1 至 RC.4 的 Node 用户也应升级，避免开启会话证据时在垃圾回收期间崩溃。RC.5 已包含该修复。

## 安装与检查

| 环境 | 安装 | 验证 |
| --- | --- | --- |
| Rust | `cargo add orchest@0.3.0` 和 `cargo add orchest-provider@0.3.0 --features llm` | `cargo tree -p orchest --depth 0` |
| Python | `python -m pip install --upgrade orchest-py==0.3.0` | `python -m pip show orchest-py` |
| Node | `npm install orchest-sdk@0.3.0` | `node -e "require('orchest-sdk')"` |

预编译 SDK 覆盖 Linux x64 和 ARM64（glibc）以及 macOS ARM64。Node 安装时保留可选依赖，确保加载同版本的原生平台包。源码开发使用 `npm install` 后再运行 `npm run build:native`。

## 运行与会话

1. 先备份持久化会话，升级读取端，再启用写入新日志事件的服务。旧读取端可能无法识别执行描述、可靠输入和持久审批记录。
2. 恢复时确认授权域、策略和工具修订版本仍然匹配。检查结果过期时重新读取会话并核实工具执行情况，避免重复执行已有副作用的调用。
3. 每个 Agent 同时运行一个任务。异步运行需要持续消费事件，提前离开时关闭运行句柄。按请求 ID 回复审批。会话证据需要显式开启，查询前须授权。
4. 参阅 [Python](sdk-python.md)、[TypeScript](sdk-typescript.md) 和 [Rust 快速开始](quickstart.md)。

## 模型与工具

- Rust 完整构造 `RequestOptions` 时补上 `generation: None` 或使用默认值。穷举匹配 `ContentBlock` 时处理 `AssistantPhase`。保留完整助手历史以续接思考签名和工具结果。
- [模型发现与预检](model-protocols.md)和[协议生成选项与原生接口](protocol-conformance.md)是 Rust API。三端共用流式校验。能力由具体部署决定，所需能力必须同时出现在同一协议上。
- 检查本地和 MCP 工具的参数 schema。使用自包含的 JSON Schema，避免文件或网络引用。模型返回的参数必须是对象。矛盾的流或无效参数会阻止整批派发。不要从流式片段自行执行工具。

## 语音支持与验证边界

Rust 双工 TTS 启动时传入声音和音频格式，使用返回的类型化输入句柄。构造 `StreamEvent::AudioDelta` 时补上可选双工上下文。

| TTS 方言 | 追加与 Flush | 取消与关闭 |
| --- | --- | --- |
| Aliyun CosyVoice | 任务启动后追加，Flush 结束任务，同连接开启下一任务 | 取消当前任务，关闭时等待任务完成 |
| Volcengine | 会话启动后追加，Flush 结束会话，同连接开启下一会话 | 等待取消确认并丢弃旧音频，关闭时等待连接结束 |
| MiniMax | 任务启动后追加，Flush 确认位于当前音频之后 | 等待取消确认，关闭时等待任务完成 |

0.3.0 发布时双工行为按协议样本验收。后续[真实合成验收](../hotfix/2026-12-22/issues/001-tts-live/spec.md)覆盖阿里云和火山引擎的指定音色，MiniMax 待验。两家服务返回了原生字词时间戳，SDK 尚未提供统一的双工词级对齐事件。流式 ASR 真实录音回放由 [#353](https://github.com/jianantian/orchest/issues/353) 跟踪。
