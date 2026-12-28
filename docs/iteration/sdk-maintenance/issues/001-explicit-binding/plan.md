# #528 · 实施步骤

阅读 [#466 约定](../../../explicit-binding/issues/001-explicit-binding/spec.md)及 [P3 对照](../../../sdk-maturity/issues/011-provider-journey/results.md)。修改[协议探针](../../../../../scripts/protocol-audit/probe.rs)、回环断言、指南与迭代状态。

1. 限定到宿主实际使用的公开构造方法，绑定带路径前缀的版本根地址，覆盖错误后缀。
2. 同一输入运行正常、503、断流和 400 组。复验公开包与源码，检查工具次数、最终交付和重试。
3. 记录结果与下一次反馈需要的最少信息，区分 SDK 能力和宿主配置。
