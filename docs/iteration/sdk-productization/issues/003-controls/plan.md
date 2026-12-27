# 计划

1. 对照 galac 的 agents/mod.rs、runtime.rs、orchest.rs 以及 run 的 actor、supervisor、input、delivery 和 bindings/run。先在 tests/host_controls.rs 写独立消费者。
2. 在 crates/orchest/src/run 增加控制与结果类型。成功初始化才开放命令。工作者追加后才确认。复用主事件中继归集最终结果，保留绑定的 EOF 和 close 契约。
3. 用本地模型覆盖取消、启动失败和慢消费，检查现有审批、重启、可靠输入以及 Python 和 Node 回归。补充接入指南。
