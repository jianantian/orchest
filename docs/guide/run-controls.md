# Rust 宿主如何控制一次运行

从 0.5.0 开始，宿主可以保留一个主事件消费者，把 RunHandle 放进 Arc 供其他请求共享。无需为等待就绪而调用 subscribe_events。参见[可运行的独立消费者](../../crates/orchest/tests/host_controls.rs)。

普通任务、带引用的对话和单步决策如何判定成功，见[运行完成指南](run-completion.md)。结构化完成参数从 [0.7.0](../releases/0.7.0.md) 开始提供。

## 启动和输入

让主事件消费者持续读取并回答即时请求。RunStarted 可能早于授权、存储或工具初始化。需要展示控制状态时调用 handle.ready().await。它只描述此刻的命令入口。直接提交时 submit_live 已经等待就绪。宿主可以为等待设置超时。

```rust
use orchest::run::{LiveInput, RunControlError, RunHandle};

async fn send(handle: &RunHandle, text: String) -> Result<(), RunControlError> {
    let ticket = handle.submit_live(LiveInput::Message(text)).await?;
    ticket.accepted().await
}
```

- 普通用户消息选 Message。Steer 会写入系统角色，只接受宿主已经授权的指令。无需回执的旧调用 inject_message 和 steer 保留。
- 拿到票据只证明已排队。若当前步骤仍阻塞，先返回票据或交给另一任务等待，避免握着宿主锁或阻断事件消费。当前工作者实际追加到内存日志后，accepted 才成功。它不保证下一次模型看见、持久化或跨重启保留。
- 最后一步可能直接结束。Unconfirmed、丢弃票据或等待超时都不能据此自动重发。需要按 ID 查询、撤回、去重和重启恢复时，启用支持该能力的会话存储，用 reliable_input 提交 Correction 或 FollowUp 并按收据推进。即时命令不能替代可靠输入。
- 取消用 handle.cancel(Cancellation::user())，第一次原因保留。返回值说明是否新发起取消，不证明已中止，也不撤销外部效果。不可中断工具可能仍在收尾。

## 读取根结果

```rust
use orchest::run::{EventReceiver, RunHandle, RunOutcome, RunOutcomeError};

async fn finish<F, Fut>(
    handle: &RunHandle,
    events: &mut EventReceiver,
    mut observe: F,
) -> Result<RunOutcome, RunOutcomeError>
where
    F: FnMut(orchest::events::RuntimeEvent) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    while let Some(event) = events.recv().await {
        // 在此处理即时审批、流式预览和用量。不要在第一次 RunFailed 时退出。
        observe(event).await;
    }
    handle.outcome()
}
```

示例中的 observe 是宿主的事件处理函数。outcome 为非阻塞读取，允许共享所有权。根事件中继在重启时清空上一尝试的结果，关闭主流前才发布最后一次结果。次订阅可能丢事件，不能代替主流。若还需要等待后台任务释放资源，现有 wait(self) 可在归还句柄所有权后使用。

| 结果 | 宿主动作 |
|---|---|
| Completed | 检查 stop_reason，尤其是 MaxTokens 截断，再做业务验收 |
| Failed | 使用 kind 分类并保留 error |
| Aborted | 查看 cancel_reason 和 reason。没有取消原因时可能是监督器放弃恢复，不能一概记为用户取消 |
| WaitingForApproval | 保留等待状态，从会话检查审批键与观察位置，再决定是否接管 |
| Pending | 主事件中继还未结束，继续读主流 |
| Missing | 缺失根结果，保留未知并核验会话。主动关闭接收器也不能证明运行结束 |
