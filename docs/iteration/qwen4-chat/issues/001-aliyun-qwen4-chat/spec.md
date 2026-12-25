# 001 · Aliyun Qwen4 Chat provider

GitHub issue：[#462](https://github.com/jianantian/orchest/issues/462)。

## Background

Qwen4-Max（旗舰多模态）与 Qwen4-35B-A3B（开源稀疏 MoE，35B 总参 / 约 3B 激活）
均为 OpenAI 兼容 Chat，思考方言为顶层 `enable_thinking`（布尔）+ `thinking_budget`
（思考 token 上限），SSE 思考增量在 `delta.reasoning_content`，usage 细分报告
`prompt_tokens_details.cached_tokens` 与 `completion_tokens_details.reasoning_tokens`。
端点与定价锚点见 `docs/external/aliyun/qwen4-chat.md`。

## Goal / Scope

新增 `aliyun` Chat `ProviderEntry` + `AliyunProfile`，catalog 增加
`aliyun/qwen4-max`、`aliyun/qwen4-35b-a3b` 两行，并接入 `deployment_model`
能力事实匹配。凭据：显式 `api_key` > `DASHSCOPE_API_KEY`。默认基址
`https://cn-beijing.maas.qianwenaiapi.com/compatible-mode/v1`；`api_url` 覆盖
按 `/chat/completions` 后缀 / `/v1` 后缀 / 服务根三种形态规范化。

## Acceptance Criteria

- [x] `provider_entry("aliyun")` 存在且仅声明 Chat；`normalize_provider_model("aliyun/qwen4-max")` 解析成功。
- [x] thinking Off → 请求体 `enable_thinking: false`；Minimal…Max 任一档位 → `enable_thinking: true`，不发送 `reasoning_effort` / `thinking` 字段。
- [x] `thinking_budget_tokens` 且思考开启 → `thinking_budget`；思考关闭时不发送。
- [x] temperature / top_p 在思考与非思考模式下均透传。
- [x] `CachePolicy::Long` 降级为 Auto 并记录 `aliyun_cache_automatic` adjustment。
- [x] `include_thinking: false` + Strict → `unsupported_reasoning_output_exclusion` 错误；Coerce → 关闭思考并记录 adjustment。
- [x] SSE `reasoning_content` 增量映射为 Thinking 事件；usage `reasoning_tokens` / `cache_read_tokens` 正确，`cache_write_tokens` 恒 0。
- [x] catalog 两行：1M 上下文、991K 最大输入、128K 最大输出（思考模式 256K，`ThinkingSpec.max_output_tokens`）、256K 思维链上限、Text+Image 输入、CNY 定价（10/30 与 0.4/2.4，缓存命中 0.5 / 0.02）。
- [x] `deployment_model` 在默认端点命中两行；自定义端点不继承能力事实。
- [x] `Registry::with_builtin().chat().id("aliyun/qwen4-max").build(..)` 真实完成思考流式推理（Thinking 事件非空、`reasoning_tokens > 0`、答案正确）与工具两轮回填（`ToolUse` stop → 回填 → `EndTurn` 终答引用工具结果）。`aliyun/qwen4-35b-a3b` 同样通过。
- [x] `cargo test -p orchest-provider-http`、`cargo test -p orchest-provider --features llm`、`cargo clippy -p orchest-provider-http -p orchest-provider --all-targets -- -D warnings`、`cargo fmt --check` 通过。
- [x] 输出上限按思考模式区分（review P2）：构造按跨模式绝对上限（256K）校验，请求按当前模式上限（非思考 128K / 思考 256K）校验；deployment facts 覆盖优先于 catalog 思考上限；边界测试覆盖 128K/128_001/160K/256K/256_001 与覆盖场景。
- [x] live 测试并发消费事件通道（`tokio::join!`，review P2），无背压死锁；答案断言为 `trim()` 后精确等于 `9.9`（review P3）。

## Notes

- 视频输入上游存在，但共享 Chat 信封丢弃 Video block，目录不声明 Video，避免过度承诺。
- 思考档位无 wire effort 旋钮：所有非 Off 档位都降为 `enable_thinking: true`，
  深度由 `thinking_budget` 控制；capabilities.efforts 声明全部非 Off 档位。
- 不改 `Deployment::new` 白名单；在线发现路由不在本 issue 范围。