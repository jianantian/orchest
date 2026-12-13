# 003 接通批量与流式 ASR

## 背景

用试点验证过的构造路径覆盖其余语音识别服务。

## 目标与范围

接通批量与流式 ASR。以[详细设计](../../design.md)为边界，不在 SDK 引入模型选型策略。

阿里云流式 ASR 可通过 options.ca_cert_pem 增加本次连接的信任根。该字段只用于 TLS，不进入 run-task。

## 验收条件

- [x] 显式 ASR 调用在已知操作不匹配时返回 unsupported_operation 并提示正确入口。自定义部署允许复用公有模型名。
- [x] 为每条 ASR 路由记录实际上游选择字段、可覆盖条件、能力和计量依据。测试同名冲突、批量流式误用、旧默认值及 finalize 能力。保留已发布的选择器兼容行为。
- [x] 从三语言公开入口验证阿里云批量与流式请求。用火山 fixture 核对资源头、固定字段、事件和计量。不能表达的模型在连接前失败。
- [x] 比较构造、首个转写延迟及持续发送时的路由解析次数。
- [x] 在可用的批处理与流式识别路径分别捕获请求，未列出的兼容 ID 不会被默认值覆盖。

## 上游字段和计量边界

| 服务 | 请求选择字段 | 覆盖与计量 |
| --- | --- | --- |
| Aliyun batch | JSON model | 使用配置模型，保留用量 |
| AssemblyAI batch | speech_model | 沿用同名选项覆盖，按生效值计量 |
| Speechmatics batch | operating_point | 沿用同名选项覆盖，按生效值计量 |
| Aliyun streaming | run-task payload.model | 仅已知模型和默认端点适用内置单价 |
| Deepgram streaming | 查询参数 model | 仅已知模型和默认端点适用内置单价 |
| ElevenLabs streaming | [Realtime 的 model_id](https://elevenlabs.io/docs/api-reference/speech-to-text/v-1-speech-to-text-realtime) | 旧目录名 scribe-v2-realtime 映射为 scribe_v2_realtime，其余逐字传递，无内置单价 |
| Soniox streaming | 首帧 model | 沿用选项覆盖，按生效值计量，无内置单价 |
| Volcengine streaming | 资源头及 request.model_name | 仅 bigmodel，配置和请求选项都在连接前检查 |

查询参数中的模型必须与配置一致。流式 finalize 能力沿用各协议描述符，批量入口不支持 finalize。
