# 显式部署推理与执行控制

已完成 [#555](issues/001-reasoning/spec.md)，并按 [#519](issues/002-execution/spec.md) 复验调用边界。两个协议共用现有传输、流和工具续接。宿主决定部署能力与业务重做。成功标准为两种协议的本地请求逐字段匹配、执行控制矩阵的请求数与停止条件可复验、旧入口回归通过。无需宿主仓库、真实凭据或发布。

[执行控制复验结果](issues/002-execution/results.md) · [模型接入指南](../../../guide/model-protocols.md)

[PR #571](https://github.com/jianantian/orchest/pull/571) 已合并，10 项 CI 全部通过。验收使用本地 HTTP 服务，未调用付费模型。本次迭代未发版。
