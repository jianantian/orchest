# 实施步骤

1. 阅读 WORKFLOW.md、0.7.0 发布指南、015 的验收记录和发布工作流，核对标签与合并提交。检查注册表版本、归档摘要与公开依赖。
2. 在独立目录使用 scripts/verify-published-rust.sh、存储契约示例和 scripts/sdk-candidate 中的消费者与恢复夹具。仅用公开包，在三端交叉检查旧会话。
3. 对照同一 galac 快照的原始锁文件、最小升级和上轮已验收的宿主迁移。保留分组结果和跳过项。
4. 更新本验收记录、docs/iteration 下的路线图与 PRD、README.md、docs/guide 和 docs/releases/0.7.0.md，检查示例、链接和版本一致性。
