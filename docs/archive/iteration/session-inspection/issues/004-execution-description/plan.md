# 004 执行描述与配置差异实施计划

[本项规格](spec.md) · [阶段 PRD](../../prd.md) · [设计 §3](../../../../../todo/session-compaction-and-recovery.md) · [开发约定](../../../../../../CONVENTIONS.md)

## 先读文件

以下路径相对仓库根目录。

读 `crates/orchest/src/run/{config,actor}.rs`、`crates/orchest/src/session/{log,store}.rs`、`crates/orchest/src/tool/registry.rs` 与 `docs/adr/0005-host-integration-contract.md`。

## 变更文件

新增 `crates/orchest/src/session/inspection/description.rs`，更新 `crates/orchest/src/run/{config,actor,checkpoint_tests}.rs`、`crates/orchest/src/session/log.rs`、报告及跨版本夹具。

## 实施步骤

1. 先以缺字段、重排、交接和中途退出的日志固定比较矩阵。定义宿主提供的非敏感域标识与修订号，禁止直接序列化 AgentConfig。
2. 核对 Session v2 编码和旧读者行为。用有序记录关联 RunStarted 或 Handoff 与生效描述，确保在首次依赖该配置的许可判断之前可用。记录兼容性与升级说明。
3. 在窗口回填和工具注册完成后取有效值。历史许可按授予位置查描述，当前报告按观察位置查描述。跨边界缺失时保留未知。
4. 实现纯比较函数。对工具按身份稳定排序，区分集合已知且为空与集合未知。测试只改变一个字段时其他字段不受影响。

## 验证

执行 `cargo test -p orchest --lib session::inspection`、`cargo test -p orchest --lib run::checkpoint_tests` 和 003 的 SQLite 集成测试。检查新旧序列化样本及敏感标记。
