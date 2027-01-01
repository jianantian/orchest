# 007 三语言接口与能力发现实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §4](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 `crates/orchest/src/capabilities.rs`、`crates/orchest/src/bindings/session.rs`、`python/tests/test_async_run.py`、`js/tests/async-run.test.cjs` 及 `.github/workflows/sdk.yml`。

## 变更文件

修改 `crates/orchest/src/{capabilities,bindings/run,bindings/session}.rs`、`crates/orchest-{py,node}/src/{lib,run_stream}.rs`、`python/orchest/__init__.py` 和对应 .pyi、`js/index.js`、`js/types.d.ts`、`js/native.d.ts` 与生成声明。扩展上述测试和 `crates/orchest/tests/fixtures/sdk-runtime-events.json`，更新 `docs/guide/{quickstart,sdk-python,sdk-typescript}.md` 和 CHANGELOG.md。

## 实施步骤

1. 定义共享结果向量、位置编码与错误映射。以 Rust 测试生成或校验样例，确保两种绑定不自行决定重试条件。
2. 接入运行句柄和离线存储路径。检查异步等待期间不持有 Python 解释器锁、不阻塞 Node 事件循环，调用方取消等待不能撤销持久提交。
3. 补齐公开导出、类型与能力发现，分别用持久和不支持后端跑同一组样例。将查询后的每种宿主动作写入指南。
4. 按现有安装包流程从仓库外执行样例，核对夹具复制路径、导出名与旧接口。

## 验证

运行 `npm run build:types` 与 `cargo test -p orchest --features sqlite-session --test reliable_input`。按 SDK 工作流安装 wheel 和 npm 包，在各自隔离目录运行 `python -m pytest tests/test_async_run.py` 和 `node --test js/tests/async-run.test.cjs`。
