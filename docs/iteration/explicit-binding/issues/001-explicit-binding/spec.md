# #466 显式绑定 Responses 和 Messages

## 背景

部分网关没有模型列表。现有路由要求能力证据，官方 Responses 构造器限制端点和模型。

## 目标与范围

通过 orchest_provider::routing::bind_explicit(api, api_root, api_key, model) 返回固定部署的 ModelAdapter。仅覆盖文本、流式输出和工具调用。

## 验收标准

- [x] 构造时不联网，不查目录和环境凭证。拒绝 Chat、空凭证、空模型、非法根路径及已带推理后缀的地址。
- [x] 保留版本路径和带斜杠的模型 ID。仅追加一次协议后缀，分别发送 Bearer 或 x-api-key 与 anthropic-version。
- [x] 能力来源为 Assumed，不推断价格、上下文或思考等级。默认兼容模式的 Medium 与 Off 均省略思考等级，严格模式只接受 Off，拒绝其他等级及思考预算。响应记录默认等级调整。自动缓存不发送标记，拒绝 Long。
- [x] 两个独立本地端点都能在默认选项下流式调用工具、回放结果并返回文本。
- [x] 鉴权失败、畸形或中断的流及重定向均失败，不泄漏凭证，不切换部署或协议。
