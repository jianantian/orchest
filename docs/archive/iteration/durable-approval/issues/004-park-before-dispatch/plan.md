# 004 建立首次等待与安全暂停实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §5](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 `crates/orchest/src/run/actor.rs` 中的 run_parallel_tool_batch_if_allowed、run_before_tool、decide_permission、await_tool_approval 与 build_startup_log。核对同目录 `request.rs`、`supervisor.rs`、`config.rs`、`handle.rs` 和 `crates/orchest/src/tool/policy.rs`。

## 变更文件

修改 `crates/orchest/src/run/{actor,config,handle,mod,supervisor}.rs`、`crates/orchest/src/events.rs`，新增 `crates/orchest/src/run/approval.rs` 与 `crates/orchest/tests/durable_approval.rs`。若扩展事件流，同步两端事件类型与映射测试。

## 实施步骤

1. 先在所有启动入口的 close_interrupted_step 之前设置持久等待保护，覆盖监督重启与显式新输入。未接入安全继续前一律停止推进。
2. 在有效调用进入首次 Ask 时保存参数并校验描述。将前序工具结果、请求编号及等待写入一致前缀，避免沿用会暴露参数的即时 payload。
3. 等待确认后通知宿主，区分暂停与运行终态。检查 supervisor、句柄和 SDK reservation 对写权的持有，验证暂停完成后独立连接可接管。
4. 用改写计数 Hook、拦截通知的测试闸门及失败存储复现各截点。逐项回归即时审批与既有请求协议。

## 验证

运行 `cargo test -p orchest --features sqlite-session --test durable_approval`、`cargo test -p orchest permission` 和 `cargo test -p orchest checkpoint`。验证入库位置先于通知且普通恢复不写入。
