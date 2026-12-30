# 显式部署推理与执行控制

先完成 [#555](issues/001-reasoning/spec.md)，再按 [#519](issues/002-execution/spec.md) 复验调用边界。两个协议共用现有传输、流和工具续接。宿主决定部署能力与业务重做。成功标准为两种协议的本地请求逐字段匹配、执行控制矩阵的请求数与停止条件可复验、旧入口回归通过。无需宿主仓库、真实凭据或发布。

[执行控制复验结果](issues/002-execution/results.md) · [模型接入指南](../../guide/model-protocols.md)
