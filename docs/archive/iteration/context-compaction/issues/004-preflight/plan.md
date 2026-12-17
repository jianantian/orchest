# 004 调用前处置与重试上限实施计划

## 先读文件

先读[本项规格](spec.md)、[PRD](../../prd.md)、[设计 §2](../../../../../todo/session-compaction-and-recovery.md)和仓库根目录的 `CONVENTIONS.md`。前置依赖为[003](../003-safe-compaction/spec.md)。下列源码路径相对 `crates/orchest/src/`。

- run/actor.rs 的 call_model_phase、validate_context_window、compact_after_model 和取消路径。
- run/supervisor.rs 的 is_restartable_run_failure、run/retry.rs、events.rs、hook/mod.rs、hook/runner.rs。

## 变更文件

- run/actor.rs、run/compaction.rs、run/supervisor.rs、events.rs。按缩减信号调整 hook/mod.rs 和 hook/runner.rs。
- run/tests.rs、run/cancel_tests.rs、run/checkpoint_tests.rs 以及受失败分类变更影响的绑定映射。

## 实施步骤

1. 写捕获请求的模型替身，在冷却内插入大工具结果，开启重启策略，分别重现过早失败与重复尝试风险。
2. 将估算与发终态拆开。先对实际候选估算，向宿主提供一次明确的缩减机会，不盲目重放具有副作用的 Hook。
3. 用 step 内共享状态管理一次摘要机会，进入适配器前扣除。提交前在候选上重组并重估，校验通过才更新重试快照，复用已校验请求。后置路径共享同一上限。
4. 检查本地容量拒绝、adapter 错误与停止原因三个出口，在普通重试和 supervisor 重启前分别分类，核对错误序列化、终态事件和 Hook 次数。保留正常模型重试策略。
5. 注入摘要期间取消、摘要成功后普通请求失败、二次组装超限，核对发送次数和实际输入。

## 验证

```sh
cargo test -p orchest --lib run::
cargo test -p orchest --lib --features sqlite-session,session-evidence run::
```

逐条对照 spec，记录测试名、预期与实际结果。按 PRD 处理用户可见变更和合并检查。
