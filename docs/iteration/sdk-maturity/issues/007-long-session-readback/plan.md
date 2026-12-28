# #523 · 实施步骤

读取 [公开补读契约](../../../../guide/committed-results.md)、session/results.rs、session/sqlite.rs、session/input 及[已有测量](../../../sdk-productization/issues/026-maturity-review/verification.md)。修改 examples/sdk-maturity 下的独立消费者和复现说明、此处验收记录及迭代进度。

1. 从注册表安装相同的 0.8.0，生成有唯一终态的可控工具历史。每个阶段使用独立进程，将运行数据限制在新建的临时目录。
2. 固定读者、地址和授权。构造四种单读者查询，检查结果与独立计算的期望值一致。
3. 同时调度真实追加事务及两个只读连接。核对固定历史和新增结果，保留一次已交付但未推进的检查点，换进程验证。更换会话实例，核对过期保护。
4. 独立重复，报告资源分布和正确性。结合三类完整任务决定后续重点。
