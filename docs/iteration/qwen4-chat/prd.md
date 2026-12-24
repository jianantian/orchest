# Qwen4 Chat 接入 · PRD

对应 GitHub issue：[#462](https://github.com/jianantian/orchest/issues/462)。

## 背景

通义千问 Qwen4 系列（2026-12 发布）已在阿里云百炼 / 千问 MaaS 上线。Rust SDK 的
aliyun 家族目前只有 ASR / TTS / 音乐生成，没有 Chat profile，`aliyun/qwen4-max`
与 `aliyun/qwen4-35b-a3b` 无法经 provider wall 调用。两个模型页给出的 OpenAI 兼容
端点为 `https://cn-beijing.maas.qianwenaiapi.com/compatible-mode/v1`，凭据复用
`DASHSCOPE_API_KEY`。已用真实凭据冒烟验证基础对话、流式思考与 Function Calling。

## 目标

按 ADR-0002 Phase 3 模式（共享 `ChatAdapter` + `ProviderProfile` 数据）新增
`aliyun` Chat provider，使两个模型可通过 `Registry::with_builtin().chat().id(..)`
与 `create_adapter(..)` 构造并完成真实推理。

## 范围

- `providers/aliyun/`：endpoint 解析 + `AliyunProfile`（`enable_thinking` /
  `thinking_budget` 方言、`reasoning_content` SSE、隐式缓存、usage 解释）。
- `protocol.rs`：`ALIYUN_ENTRY` 注册。
- `catalog/mod.rs`：两行模型目录（能力事实、CNY 定价）+ `deployment_model` 匹配。
- `docs/external/aliyun/qwen4-chat.md`：供应商端点与方言锚点。
- ignored live 测试：两个模型各两次真实请求（思考流式 + 工具两轮回填）。

## 不在范围内

- 视频输入编码（上游支持，但共享 Chat 信封无法表示 Video block；目录不声明）。
- Responses / Anthropic 协议端点（上游兼容，但本次只接 Chat）。
- 在线发现 / `Deployment` 路由扩展（`Deployment::new` 的 provider 白名单不变）。
- Python / Node 绑定改动（经同一条 wall 路径自动获得，无需 FFI 变更）。
- 联网搜索、代码解释器等上游内置工具。

## 成功标准

1. 两个模型经 wall 身份选择构造成功，真实完成思考流式推理与工具两轮回填。
2. `cargo test -p orchest-provider-http`、`cargo test -p orchest-provider --features llm`、
   clippy（`-D warnings`）、fmt 通过。
3. live 测试（`DASHSCOPE_API_KEY` gated）对两个模型通过并留档。