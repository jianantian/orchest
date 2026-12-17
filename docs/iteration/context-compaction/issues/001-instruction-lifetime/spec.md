# 001 指令寿命和重放

[迭代 PRD](../../prd.md) · [实施计划](plan.md) · 前置依赖为现有 Session v2 与运行控制契约

## 背景

初始提示和 steer 都投影为 System。当前压缩只挑第一条 System，后续指令可能既未进入摘要也未保留。仅凭角色无法判断来源和有效期。

## 目标与范围

在 Rust 固定持续指令的身份、替换和撤销语义，区分已有引导、用户消息及单次 Hook 材料。保留历史原文与当前生效视图的区别。此项不提供持久提交回执。

## Rust 接口与持久表示

- RunHandle 提供 `set_instruction(&self, key: &str, text: &str)` 与 `revoke_instruction(&self, key: &str)`。沿用 steer 的即时投递语义，在 worker 处理命令后生效。键精确匹配，空文本仍是设置，只有显式撤销才删除。
- SessionEventKind 增加 `InstructionChanged { key: String, text: Option<String> }`，None 表示撤销。沿用可扩展的 Session v2 事件编码，旧数据无该事件时活动集合为空。旧读者无法解码新事件时必须报错。
- SessionProjection 单独折叠有序的活动指令，同键更新移至最新位置。普通历史不复制这些指令。通过 `model_messages()` 将它们放在开头已有的 System 之后，供每步 Hook 和 adapter 使用。摘要、Handoff 历史不包含此集合，交接时清空。证据不把额外插入的指令误标成原始历史位置。

## 验收标准

- [ ] 初始提示 S、持续指令 k=A、同键更新 k=B 后压缩并恢复，实际请求有 S 和唯一有效的 B，A 不再作为活动指令。撤销 k 后再压缩、重放，A、B 均不复活。
- [ ] 不同标识的指令互不覆盖。重复撤销不影响其他指令。既有 steer 在当前会话内经过压缩仍可见，不能因缺少有效期推断出跨会话授权。
- [ ] 同一用户先说 A 再更正为 B，本轮尚未处理的各条 User 更正按顺序原样保留至本轮完成。候选重试不将其提升成 System，before_model 临时材料不写入会话投影或摘要。
- [ ] 含多条旧 System 的可读日志按原相对顺序保留这些指令，不静默推断撤销。遇不支持的 schema 在调用模型前明确失败。
- [ ] 连续追加与从持久事件折叠得到同一活动视图。Handoff 不向目标代理额外注入已撤销指令或源代理私有提示。
