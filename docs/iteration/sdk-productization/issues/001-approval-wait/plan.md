# 001 · 持久审批等待的公开契约

跟踪 [#472](https://github.com/jianantian/orchest/issues/472)。只改绑定声明、示例和验收，运行时行为保持不变。

## 先读

- `crates/orchest/src/run/approval.rs` 中首次派发前等待的持久记录与请求类型。
- `crates/orchest/src/bindings/run.rs` 中的根事件分类、重启清理及 EOF 限制。
- `python/tests/test_async_run.py` 和 `js/tests/async-run.test.cjs` 中的审批恢复用例。

## 实施步骤与改动范围

1. 在 `python/tests`、`js/tests` 添加纯消费者检查，先在修复前确认指南中的审批分支被拒绝。检查三种终态、等待、非法类型和条件收窄，不通过宽泛的事件联合规避错误。
2. 修正 `python/orchest/__init__.pyi` 和 `js/types.d.ts`、`js/native.d.ts`。校准包装层说明，通过 `npm run build:types` 更新生成声明。
3. 将严格检查接入 `scripts/verify-sdk.sh` 和 SDK 包工作流，保证读取实际安装的声明。更新 Python、TypeScript 指南与 `CHANGELOG-SDK.md`。
4. 执行 `./scripts/verify.sh`，核对生成声明、已安装包的类型与运行结果，以及 SQLite 跨语言恢复。记录通过、跳过及尚待验证的平台。
