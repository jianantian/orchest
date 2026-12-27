# SQLite 兼容性实施步骤

1. 复查 [P3.1 补读](../018-committed-results/spec.md)、宿主锁文件、crates/orchest 的 sqlite 与 evidence 两个后端。
2. 更新可选依赖、Cargo.lock 和 scripts/sdk-candidate/rust.sh。检查驱动读写边界并补回归测试。
3. 在隔离宿主和已发布 SDK 写入的文件上验证，记录升级代价。更新 CHANGELOG、路线图和指南。
