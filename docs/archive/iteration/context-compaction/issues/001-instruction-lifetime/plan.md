# 001 指令寿命和重放实施计划

## 先读文件

先读[本项规格](spec.md)、[PRD](../../prd.md)、[设计 §2](../../../../../todo/session-compaction-and-recovery.md)和仓库根目录的 `CONVENTIONS.md`。前置依赖为现有 Session v2 与运行控制契约。下列源码路径相对 `crates/orchest/src/`。

- [控制入口](../../../../../../crates/orchest/src/run/handle.rs)、run/actor.rs 的 Steer、Inject 与 Handoff。
- session/log.rs 的 apply、session/store.rs 的 schema 检查、session/evidence/lineage.rs 的投影来源。

## 变更文件

- run/handle.rs、run/actor.rs、session/log.rs、run/compaction.rs。
- run/tests.rs、run/checkpoint_tests.rs。若变更事件形态，同步 session/store.rs、session/sqlite.rs 与 session/evidence/ 下事件匹配。

## 实施步骤

1. 先录制无压缩、压缩后和恢复后三份模型输入，复现第二条 System 丢失。
2. 在 spec 固定新增 Rust 接口签名与持久表示后再编码。用显式标识和操作记录有效期，不解析提示文本。旧消息保留原有角色。
3. 将受保护材料与可摘要历史分开，保留原相对顺序和事件来源。让增量投影、重放和压缩共用规则。
4. 测试同键更新、重复撤销、切换代理、旧日志和临时 Hook，核对公开导出及事件穷举匹配。

## 验证

```sh
cargo test -p orchest --lib session::log
cargo test -p orchest --lib --features sqlite-session,session-evidence run::
```

逐条对照 spec，记录测试名、预期与实际结果。按 PRD 处理用户可见变更和合并检查。
