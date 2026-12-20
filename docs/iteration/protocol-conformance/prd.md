# Protocol conformance · RC.4

以官方 [Chat Completions](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create)、[Responses](https://developers.openai.com/api/reference/resources/responses/methods/create) 和 [Messages](https://platform.claude.com/docs/en/api/http/messages) 作为各自协议的依据。SDK 的协议编码和解码独立于具体模型是否上线或支持该功能。已有部署和模型限制仍然生效。

依次完成 [流式事件与工具执行](issues/001-streams/spec.md)、[请求与续接](issues/002-contract/spec.md)、[验收与发布准备](issues/003-qualification/spec.md)。用本地样本验证请求字段、响应终态、工具关联、推理回传和用量。失败、截断、拒答不能触发工具。既有默认请求保持兼容，不能表示的选项明确拒绝。协议事件和内容保留厂商原义，应用层继续共用 ChatModel。

本迭代不新增模型白名单，不调整路由优先级。厂商托管工具与运行时 MCP 分开，协议支持不授权外部执行。独立验证官方示例和异常流，不把单个模型的行为推广到整个协议。

[ELSS Messages 思考与工具续接](issues/004-messages-effort/spec.md)（#438）修正默认请求。仅指定等级时按自适应模式发送，显式预算保留固定模式，关闭思考时不推导预算。

[流式终态冲突](issues/005-terminal-conflicts/spec.md)（#439）要求在工具派发前检查整条流的拒答与结束原因，并核对 Responses 函数项的完成状态。

[工具回合完整性与持续验收](issues/006-turn-validation/spec.md)（#440）按协议保存整轮证据。任何一项不合法时整批不进入审批。用本地及 MCP 两条路径验证。
