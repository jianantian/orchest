# 003 安全切点与候选提交实施计划

## 先读文件

先读[本项规格](spec.md)、[PRD](../../prd.md)、[设计 §2](../../../../../todo/session-compaction-and-recovery.md)和仓库根目录的 `CONVENTIONS.md`。前置依赖为[002](../002-request-budget/spec.md)。下列源码路径相对 `crates/orchest/src/`。

- run/compaction.rs 的 align_split_to_tool_boundary、hook/runner.rs 的 run_before_compact。
- run/actor.rs 的 compact_after_model、session/log.rs 的工具结果合并、session/evidence/lineage.rs。

## 变更文件

- run/compaction.rs、run/actor.rs、run/config.rs、session/evidence/lineage.rs。
- run/evidence_test.rs 及 run/compaction.rs 内的切点与失败测试。

## 实施步骤

1. 用改写 Hook 加失败模型重现误提交，记录日志长度、消息、成功通知、冷却和证据。
2. 从 001 的受保护集合和 002 的容量计算生成候选，先按调用 ID 分组，再选择合法边界。无法摘要时返回具体原因。
3. 让 Hook 仅改候选。按实际包装后的摘要请求预检，在独立调用中处理取消、无文本和不完整响应。
4. 用显式成功结果替代消息差异判断。校验替换后的角色、配对、保护项及容量，提交后才更新冷却和成功通知。
5. 重放日志并核对成功与失败的证据关联，覆盖相邻多次压缩和已撤权材料。

## 验证

```sh
cargo test -p orchest --lib compaction
cargo test -p orchest --lib --features session-evidence compaction
```

逐条对照 spec，记录测试名、预期与实际结果。按 PRD 处理用户可见变更和合并检查。
