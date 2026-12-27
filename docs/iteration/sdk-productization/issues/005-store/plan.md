# 实施计划

1. 阅读 session/store、inspection、input、run 的恢复路径和既有 SQLite 集成测试。
2. 在 examples/rust/session-store-contract 中加入独立的开发期检查库及示例测试，工作区注册为不可发布。用公共消费者和隔离存储验证各项声明。
3. 通过子进程验证崩溃后重开，再从临时工作区对归档运行。记录结果并更新接入指南及路线图。
