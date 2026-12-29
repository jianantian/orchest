# 工具提交后结束运行

**Rust 0.10.0 起可用。** 0.9.0 及更早版本的普通工具返回结果后，运行循环会继续请求模型。工具选择、最大步数和取消分别控制派发、上限和中断，均不表达成功交付。

如果宿主已经提交了完整答复，额外总结可能增加一次请求，甚至让已完成的工作以模型错误结束。此时可以在受信的 Rust 工具实现里返回 `ToolOutput::Complete { receipt, output }`。Python 和 Node 的工具回调目前没有此入口。

## 在宿主决定是否已经交付

宿主可以在工具的输入 schema 里定义一个可选布尔字段，例如 finish，并告诉模型只有本次答复完整时才请求结束。字段的名称及含义由工具定义。权限检查、业务验收、写入和去重仍在宿主内。以下函数只处理已经拿到提交结果的分支。

```rust
use orchest::tool::ToolOutput;
use serde_json::Value;

fn after_commit(input: &Value, receipt: Value, approved_reply: Option<String>) -> ToolOutput {
    if input.get("finish").and_then(Value::as_bool) == Some(true) {
        if let Some(reply) = approved_reply {
            return ToolOutput::Complete { receipt, output: Value::String(reply) };
        }
    }
    ToolOutput::Immediate(receipt)
}
```

- `receipt` 走普通工具事件、钩子和会话历史。可能被模型在后续轮次读到。只放允许披露的回执字段。工具执行失败应返回 `Err(ToolError)`，SDK 不根据成功值里的字段猜测业务错误。
- `output` 是宿主已批准的根输出。默认接受字符串。配置 result_schema 时只接受通过校验的 JSON 对象。工具输出钩子检查回执，宿主需单独确认根输出可交付。
- 只有进度、排队状态、提交结果不明、仍需总结或纠正时，保留普通返回路径。外部动作可能已发生，重新尝试前按产品的幂等键对账。已由工具发布给用户的答复，不要在收到根结果后重复发送。

## SDK 如何处理一批工具

| 条件 | 行为 |
|---|---|
| 本批所有调用都同步成功，恰好一次显式完成，回执未改变，输出符合契约 | 保留整批回执，以 EndTurn 正常结束。没有额外模型调用或伪造的助手消息 |
| 没有完成请求、多个请求、跳过、拒绝、工具失败或异步任务 | 依原有规则处理回执，允许后续模型纠正。并行完成顺序不决定根输出 |
| 工具回执被钩子改写、所选回执或输出超过工具长度限制、输出类型或 schema 不符 | 放弃本次直接完成，保留实际回执供模型续轮 |
| 持久审批 | 等待时不派发。恢复后只有原批次为单调用时可以直接结束 |
| 交接、取消、钩子中止、预算超限、上下文授权失效 | 保留原有控制语义，不把这次完成请求当成成功 |

继续排空主事件流后读取 `RunHandle::outcome()`，也可用既有会话结果接口补读。工具事件与模型流中的 ToolUse 只表示该阶段的事实。可靠输入的更正如果先于终态提交被接纳，仍进入下一轮。完成意图只在本批有效，恢复时不会从历史 JSON 推断或重放。外部动作与 SDK 会话的提交没有跨系统原子性。

参见[可运行的 Rust 测试](../../crates/orchest/tests/tool_completion.rs)和[回归证据](../iteration/sdk-feedback/issues/009-tool-completion/results.md)。
