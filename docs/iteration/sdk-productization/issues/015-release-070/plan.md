# 实施步骤

1. 阅读 WORKFLOW.md、ADR-0003、ADR-0004、0.6.0 发布说明及本迭代 011 至 014 的验收记录。比较合并主线与试合并源码树。
2. 修改 Cargo.toml、两个绑定清单、package.json、npm 平台清单和两份锁文件。更新 CHANGELOG.md、CHANGELOG-SDK.md、发布指南、路线图及本验收记录。
3. 运行两套 release-check、release-publish 的 dry-run 与 scripts/verify.sh。通过 scripts/sdk-candidate 从冻结源码树构建，检查制品内容并安装到独立环境，用三端读取和恢复旧会话。
4. 只在独立 galac 源码副本上运行原测试及上一轮迁移与夹具，按用例对照。冻结提交后复核构建输入及归档，检查远端平台矩阵。
