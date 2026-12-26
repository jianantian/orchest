# 003 接入运行时并验证三端恢复 · 实施计划

## 先读

设计第 5.3–5.4、7–9 节、[恢复复查](../../../../review/session-recovery.md)、`crates/orchest/src/run/preflight_tests.rs`。

## 预计修改

`crates/orchest/src/run/` 下的配置、请求、actor 与压缩路径，`crates/orchest/tests/`，`crates/orchest-py/src/`、`crates/orchest-node/src/`、`python/`、`js/`、`docs/guide/` 和 `CHANGELOG.md`。

## 实施步骤

1. 先冻结三端配置、错误映射、Session v2 兼容用例及对照负载。串并行均绑定实际入账结果，分别核验读取与向目标模型发送的许可。
2. 新模式把响应后的压缩压力留到下一次请求前处理。组装获准候选，执行 Hook 后复核。仅允许对可定位且获准的连续历史摘要，最终校验通过才提交。
3. 为重试、恢复和审批联合旅程增加变体，保留旧测试。绑定只映射 Rust 契约，使用已安装三端产物运行同实例验证。
4. 完成工作区测试、Clippy、格式检查和两类负载对照。记录失败样本、资源变化及是否达到事先约定的质量门槛。
