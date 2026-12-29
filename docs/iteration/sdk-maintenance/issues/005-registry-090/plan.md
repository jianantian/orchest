# 正式包核对步骤

1. 读取两个发布工作流、[候选报告](../004-release-090/results.md)和迁移指南。比对远端标签、包来源、摘要和平台依赖。
2. 在仓库外使用正式依赖运行 scripts/verify-published-rust.sh、SDK 安装测试、跨语言恢复、旧库升级和 examples/sdk-maturity/check.sh --guides。沿用固定宿主快照与适配，核对新的 Cargo.lock。
3. 在 [spec.md](spec.md) 记录通过范围及限制。同步 README.md、docs/guide、docs/releases/0.9.0.md、维护 PRD 与路线图，保留历史版本的能力起点。
