# 001 · 实施计划

## 先读

- `CONVENTIONS.md`、`docs/adr/0002-protocol-layer.md`（profile 模式）
- `crates/orchest-provider-http/src/providers/deepseek/`（OpenAI 兼容 + 思考方言参照）
- `crates/orchest-provider-http/src/providers/volcengine/profile.rs`（catalog 门控参照）
- `crates/orchest-provider-http/src/protocol.rs`（`ProviderEntry` / `ProviderProfile` 默认）
- `crates/orchest-provider-http/src/catalog/mod.rs`（目录行 + `deployment_model`）
- `docs/external/aliyun/qwen4-chat.md`（端点 / 方言 / 定价锚点）

## 改动文件

1. `crates/orchest-provider-http/src/defaults.rs` — 新增 `aliyun_chat` 常量模块。
2. `crates/orchest-provider-http/src/providers/aliyun/{mod,profile,request,tests}.rs` — 新模块。
3. `crates/orchest-provider-http/src/providers/mod.rs` — 声明 `pub mod aliyun;`。
4. `crates/orchest-provider-http/src/protocol.rs` — `ALIYUN_ENTRY` + `ALL_ENTRIES`。
5. `crates/orchest-provider-http/src/catalog/mod.rs` — `aliyun_models()` + `build_catalog` + `deployment_model`。
6. `crates/orchest-provider-http/src/catalog/tests.rs` — provider 计数 9→10 + aliyun 行测试。
7. `crates/orchest-provider/tests/aliyun_qwen4_live.rs` — ignored live 测试（两模型 × 两次请求）。
8. `docs/external/aliyun/qwen4-chat.md` — 供应商锚点文档。

## 步骤

1. 写 `docs/external/aliyun/qwen4-chat.md` 锚点（端点、方言、限额、定价、来源 URL、冒烟记录）。
2. `defaults::aliyun_chat`：`API_URL`（compatible-mode 基址）、`API_KEY_ENV = DASHSCOPE_API_KEY`。
3. `providers/aliyun/request.rs`：`normalize_chat_url`（三种形态）。
4. `providers/aliyun/profile.rs`：`AliyunProfile` —
   `lower_options`（enable_thinking / thinking_budget / 缓存降级 / 采样透传）、
   `option_support`（Reasoning catalog 门控、ThinkingBudget Supported、
   OutputExclusion Strict 错误）、`chat_image_input`（catalog 门控）、
   `chat_sse_reasoning = ("reasoning_content", None)`、
   `interpret_usage`（cache_write_tokens = 0 + usage-missing 遥测）、
   `capabilities`（全档位 efforts、budget_tokens、隐式缓存）。
5. `providers/aliyun/mod.rs`：`resolve_api_key` / `resolve_url` / `build_chat_adapter`。
6. `protocol.rs` 注册 entry；`catalog` 两行 + `deployment_model` arm。
7. 单元测试（request body lowering、URL、key、SSE 思考流、capabilities）+ catalog 测试更新。
8. live 测试：wall 身份选择 → 思考流式（9.11/9.9）→ 工具两轮回填（get_weather）。
9. 验证：fmt / clippy / 两个 crate 的测试；`DASHSCOPE_API_KEY` 下跑 ignored live。