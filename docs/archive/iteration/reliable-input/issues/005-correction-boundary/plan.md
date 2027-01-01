# 005 更正纳入与最终响应竞争实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §4](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 `crates/orchest/src/run/` 下的 actor.rs、tool_exec.rs、compaction.rs、retry.rs、preflight_tests.rs 和 `crates/orchest/src/session/log.rs`。

## 变更文件

修改 `crates/orchest/src/run/actor.rs`、同目录 input.rs、compaction.rs、preflight_tests.rs，扩充 `crates/orchest/tests/reliable_input.rs`。

## 实施步骤

1. 标记工具组闭合、请求快照、预检、模型重试与正常终结的位置。在同一写入顺序中确定请求截点，截点后的更正留待下一次构造。
2. 按接收序逐一验证并纳入，确认后从投影重建请求。测试普通请求、摘要请求与重试，避免复用纳入前缓存。
3. 将检查待处理更正与提交正常终态置于同一串行决策中。若更正先行，回到受步数和预算约束的循环，禁止先广播成功。
4. 用可控模型与两个工具分别阻塞最后结果及最终文本，强制两种结束顺序，核验实际请求、日志和宿主可见结果。

## 验证

运行 `cargo test -p orchest --features sqlite-session --test reliable_input` 与 `cargo test -p orchest preflight`。按调用 ID 对比完整消息序列，单独统计摘要、普通请求和纳入次数。
