# 007 三语言审批接口与能力声明实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §5](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读取 `crates/orchest/src/capabilities.rs`、`crates/orchest/src/bindings/{run,session}.rs`、`crates/orchest-{py,node}/src/run_stream.rs`、`python/tests/test_async_run.py`、`js/tests/async-run.test.cjs` 及 `.github/workflows/sdk.yml`。

## 变更文件

更新上述接口与测试、两端 `src/lib.rs`、`python/orchest/__init__.py` 和 .pyi、`js/{index.js,types.d.ts,native.d.ts,index.d.ts}`、`crates/orchest/tests/fixtures/sdk-runtime-events.json` 和 `docs/guide/{quickstart,sdk-python,sdk-typescript}.md`。同步 CHANGELOG.md 与 CHANGELOG-SDK.md。

## 实施步骤

1. 在核心定义可序列化的命令、回执与错误。区分安装支持、后端能力和本次运行配置，接口按检查、答复、继续拆分。
2. 映射宿主授权描述、参数访问和时钟。跨异步边界释放解释器锁，不在 Node 事件循环上做阻塞 I/O。测试取消等待与释放写权。
3. 从同一夹具断言错误分类、精度、默认脱敏和旧 respond 兼容性。更新暂停事件相关的映射与类型生成。
4. 编写三种宿主示例并在隔离安装目录执行。明确审批通知只是展示信号，答复后须用新观察位置继续。

## 验证

运行 `npm run build:types`、`npm run typecheck`、`bash scripts/check-ts-event-wire-naming.sh` 和 `bash scripts/check-ts-event-variants.sh`。按 SDK 工作流在安装目录执行 `python -m pytest tests/test_async_run.py` 与 `node --test js/tests/async-run.test.cjs`。
