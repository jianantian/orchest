# 用公开 SDK 复查宿主任务

从仓库根目录运行 `bash examples/sdk-maturity/check.sh`。需要 Rust stable、uv、Python 3.12 和 Node 22。首次运行需要访问包仓库。脚本在临时目录安装 0.8.0 并核对版本与 Rust 来源，无需产品库、工作区依赖覆盖、外部模型或密钥。依赖解析遵循当前平台及注册表，比较两次耗时时请另行固定工具链、传递依赖和缓存。

临时项目直接复用[公开接口测试](../../crates/orchest/tests)，方便比较稳定包与仓库行为。

| 任务 | 检查内容 |
|---|---|
| 长任务与恢复 | host_controls 验证接纳、提前取消与未确认。durable_approval 使用仓外工具与模型，验证审批和恢复。committed_results 让 Python、Node 读取 Rust 写入的同一 SQLite，含无效位置和过期地址 |
| 流式对话 | host_completion 区分预览、来源、根输出与宿主接纳 |
| 单次调用 | atomic_completion 检查停止原因、JSON、暂时与永久错误，成功重试后只返回最终结果 |

这些是按任务组合的契约测试。产品隔离副本的执行记录及差异见[基线报告](../../docs/iteration/sdk-maturity/issues/002-host-baseline/results.md)。
