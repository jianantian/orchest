# 实施步骤

1. 阅读 P2.0 和 P2.1 对照、events.rs、run/actor.rs、run/actor/response.rs、bindings.rs 与两个宿主的消息消费者。
2. 在 examples/message-preview 组合公开运行 API 和可控模型。在相同轨迹下对照原先消费方式与只观察消息的方式。用容量为一的主流和停止读取的展示端验证控制路径。
3. 从 Rust 导出绑定事件供 Python、Node 重放，增加回归入口。SDK 运行逻辑与协议保持不变。
4. 核对隔离消费者，修订事件说明、接入指南和路线图，记录升级条件。
