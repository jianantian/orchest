# 发布步骤

1. 阅读 WORKFLOW.md、ADR-0003、ADR-0004 与 ASR 指南，更新清单、锁文件、两份变更日志和 docs/releases/0.11.0.md。
2. 更新 examples/sdk-maturity 和 scripts/sdk-candidate，验证版本、候选包与升级。
3. 合并后依次发布 Rust 和 SDK，核对注册表版本并验证独立安装。
