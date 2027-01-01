# 可撤回的消息预览

[Rust](preview.rs) · [Python](preview.py) · [Node](preview.cjs) · [运行测试](replay.rs)

这是能与 Orchest 0.6.0 一起使用的参考代码。复制对应语言的文件即可。每个运行创建一个 Preview，把**主事件流**的每条顶层事件交给 observe，同时保留原有的控制、审批、引用和用量处理。不要递归拆开子运行事件。不要同时累加原始文本和消息增量，同一段文本会出现两次。

| 变化 | 宿主处理 |
|---|---|
| start | 用 message_id 开始新草稿，清空旧内容。一次重试也有新 ID |
| append | 追加 text。由宿主决定可见范围、完整行、脱敏和刷新频率 |
| discard | 作废当前草稿。重复作废不会产生新变化 |
| end | 冻结该消息的预览，等待根结果。校验、授权或存储仍可能失败 |
| 无变化 | 保持显示，照常处理原始事件 |

收到工具开始或参数、消息中断、截断、重试、重启、等待请求或运行终态时清空草稿。新消息开始前忽略后续文本。正常完成也要让预览退出，界面可以把清除和最终替换合为一次刷新。即使没有终态，读到 EOF 或断开时也要调用 clear 并处理返回值。消息 ID 只用于关联当前尝试。

## 最小接入

下面的 Python 片段处理无交互工具的普通文本运行。调用方传入已经启动的异步运行和由宿主管理的发布函数。后者仅更新本地最新快照，返回前按业务要求过滤内容。需要审批的任务应在同一个主流中响应请求，见 [Rust 测试](replay.rs) 和[运行控制](../../docs/guide/run-controls.md)。

```python
from preview import Preview

async def receive(run, publish):
    preview, parts = Preview(), []
    try:
        async for event in run:
            change = preview.observe(event)
            if change is None:
                continue
            if change["type"] in ("start", "discard"):
                parts.clear()
            elif change["type"] == "append":
                parts.append(change["text"])
            publish("".join(parts))
        result = await run.wait()
    finally:
        if preview.clear():
            publish("")
    if (result["type"] == "run_completed" and result["stop_reason"] == "EndTurn"
            and isinstance(result["output"], str) and result["output"].strip()):
        return result["output"]
    return None
```

- Node 对 await agent.startRun 返回的对象使用 for await 循环，读完以后 await run.wait()。Rust 在主流结束后用 handle.outcome()。交付时取根结果的 output，预览可能缺段，也可能包含已经作废的段。具体分支见[完成指南](../../docs/guide/run-completion.md)。
- 要求整行的宿主应缓冲到换行，应用脱敏后再发布。需要校验后才能披露的内容（如结构化决策）应关闭预览。可撤回的界面无法收回已泄露的信息。
- 慢界面只保留最新的**可替换快照**。Rust 可用 watch::Sender::send_replace。读取方复制快照后立即释放借用，再等待网络。长文本应合并刷新，避免每个字都重建全文。不要丢弃审批或控制事件。
- 只能追加的传输无法撤回已发送的半句。可在客户端支持按消息 ID 替换和清空后再发草稿，或延迟到确认完成再发送。最终结果、引用、业务接纳和取消回执独立处理。

## 重放验证

从仓库根目录执行 `bash scripts/check-message-preview.sh`。无需网络模型或凭证。Rust 通过受控适配器跑实际重试、工具审批和取消，补充子运行、过时更新、重启、截断和无终态等事件。脚本仅把这组测试事件转换为绑定格式，逐条对照 Python 和 Node 的返回值。事件中的原始消息、工具参数与推理可能敏感，请勿导出实际业务流。
