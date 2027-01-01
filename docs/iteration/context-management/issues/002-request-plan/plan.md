# 002 用同一份历史验证请求方案 · 实施计划

## 先读

设计第 3–5 节、[输出实验](../../../../research/orchest-result-probe.md)、`crates/orchest/src/tool/metadata.rs`、`crates/orchest/src/session/log.rs`。

## 预计修改

`crates/orchest/src/run/mod.rs`、新增内部模块 `crates/orchest/src/run/context/` 及其测试，复用 `crates/orchest/src/run/context_budget.rs`。

## 实施步骤

1. 冻结同一超窗历史和旧策略对照。先用十次同版读取验证来源能绑定到实际记录，加入缺少版本和结果被截断的对照。
2. 从日志重建索引。Selection 固定必需版本和禁发项，Representation 验证原文或回执的覆盖关系，Layout 保留完整组与稳定位置，最后核算整包预算。
3. 复跑 A 的反例和双场景，记录压缩前后容量、稳定前缀、来源与依赖。未能在 Session v2 重放正例时记录差距，暂停 003。
