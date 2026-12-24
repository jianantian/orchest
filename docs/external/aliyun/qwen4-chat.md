# Aliyun Qwen4 · OpenAI 兼容 Chat

来源（2026-12-25 核对，region=cn-beijing，service-site=asia-pacific-china）：

- <https://www.qianwenai.com/models/qwen4-max?region=cn-beijing&service-site=asia-pacific-china>
- <https://www.qianwenai.com/models/qwen4-35b-a3b?region=cn-beijing&service-site=asia-pacific-china>

## 端点与凭据

- 基址：`https://cn-beijing.maas.qianwenaiapi.com/compatible-mode/v1`
- Chat 路径：`{基址}/chat/completions`
- 凭据：阿里云百炼 API Key，环境变量 `DASHSCOPE_API_KEY`（与 ASR/TTS/music 复用）。
- 旧域 `https://dashscope.aliyuncs.com/compatible-mode/v1` 可经 `api_url` 覆盖使用；
  能力事实只锚定默认端点（与其他 provider 一致）。

## 模型

| 模型 ID | 定位 | 上下文 | 最大输入 | 最大输出 | 思维链上限 |
| --- | --- | --- | --- | --- | --- |
| `qwen4-max` | 旗舰多模态（文本/图像/视频输入） | 1M | 991K（思考 983K） | 128K（思考 256K） | 256K |
| `qwen4-35b-a3b` | 开源稀疏 MoE，35B 总参 / 约 3B 激活 | 1M | 991K（思考 983K） | 128K（思考 256K） | 256K |

定价（CNY / M tokens，实时列表价；Batch 为半价，目录不表达）：

| 模型 | 输入 | 输出 | 缓存命中 |
| --- | --- | --- | --- |
| `qwen4-max` | 10 | 30 | 0.5 |
| `qwen4-35b-a3b` | 0.4 | 2.4 | 0.02 |

## 方言（相对 canonical Chat 的偏差）

- 思考开关：顶层 `enable_thinking: true|false`（布尔，无 effort 档位）。
  思考深度用顶层 `thinking_budget: <tokens>` 限制（仅思考开启时生效）。
- SSE 思考增量：`choices[].delta.reasoning_content`；正文在 `delta.content`。
- usage：`prompt_tokens_details.cached_tokens`（隐式缓存命中）、
  `completion_tokens_details.reasoning_tokens`。无缓存写入计费 token。
- 采样（temperature / top_p）在思考与非思考模式下均可传。
- 工具调用 / 结构化输出为标准 OpenAI 形状（`tools` / `response_format`）。
- 上下文缓存为隐式自动缓存；显式缓存经独立 API，不在 Chat 请求内表达。
- 输出上限由 SDK 按模式强制：非思考 128K、思考 256K（目录
  `ThinkingSpec.max_output_tokens`）；构造期按跨模式绝对上限校验，请求期按
  当前思考模式校验；显式 `max_output_tokens` facts 覆盖优先。
- 视频输入上游支持，但共享 Chat 信封无法编码 Video block —— SDK 目录只声明
  Text + Image 输入。

## 冒烟记录（2026-12-25）

真实 `DASHSCOPE_API_KEY` 对默认端点验证：两个模型的基础对话（`finish=stop`、
model 回显正确）、流式思考（`enable_thinking: true`，`reasoning_content` 与
`content` 分离，usage 含 `reasoning_tokens`）、Function Calling 两轮回填
（`finish=tool_calls` → 工具结果回填 → `finish=stop` 终答）全部通过。