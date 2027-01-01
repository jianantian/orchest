# ATIF v2 实施步骤

1. 核对 [P3.0 实验](../017-execution-evidence/verification.md)、[补读](../018-committed-results/verification.md)、ATIF 2.0 规范与 galac 轨迹草案。
2. 在 examples/ 下建立独立消费者，使用公开 API 读取授权快照，在 SDK 之外转换和核对。加入固定输入、篡改与缺失反例。
3. 运行官方校验和宿主隔离实验，记录覆盖、边界及开销。更新迭代路线图。禁止将测试材料、原始内容或本机标识写入公共样例输出。
