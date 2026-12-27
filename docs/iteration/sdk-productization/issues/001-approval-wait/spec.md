## 背景

公开 SDK 的持久工具审批会在首次派发前暂停。消费完事件后，Run.wait() 可以返回带 durable_tool_approval 请求的 request_opened。0.4.0 的 Python stub 和 TypeScript 声明只列出完成、失败和取消，指南中的等待分支无法通过类型检查。

## 目标与范围

在 Python 和 Node 的公开返回类型、生成声明、指南和安装包验收中对齐现有运行时语义。保留现有持久审批及恢复协议，不改变普通即时审批或工具执行。

## 验收条件

- [x] 从已安装 wheel 和 npm 包导入 Run 后，严格检查能穷举完成、失败、取消、持久审批等待。
- [x] 等待分支能收窄到 durable_tool_approval。普通消息和临时审批不能作为 wait 的结果。未分支就读取 request 仍应报错。
- [x] 公开指南展示等待和非等待分支，生成声明与源码一致。记录穷举匹配的升级影响。
- [x] 原生运行时用例验证首次等待未执行工具、批准后只执行一次，跨语言 SQLite 恢复仍通过。

## 本地验收记录

2026-12-27，基于主线 `794f1f9` 构建本次修改，macOS arm64，Python 3.12、Node 22。制品版本字段仍为 0.4.0，以下按来源区分。

| 来源 | 验证 | 结果 |
|---|---|---|
| PyPI 与 npm 公开 0.4.0 | 两个严格类型消费者 | mypy 2.5.0 报等待分支不可达，TypeScript 7.0.2 报 TS2678 和 TS2339 |
| 本地 wheel 和 npm 归档 | [Python](../../../../../python/tests/approval_wait_types.py)、[TypeScript](../../../../../js/tests/approval-wait-types.ts) 消费者 | 两端可穷举结果，未收窄直接访问 request 仍被拒绝 |
| 本地工作区 | `./scripts/verify.sh` | 格式、静态检查、46 个事件标签、生成声明和安装包验收通过。工作区测试汇总 1,613 通过，17 忽略 |
| 安装包复测 | `./scripts/verify-sdk.sh` | Python 52 通过，Node 44 通过，另有 3 项 GC 通过。两端各跳过一个可选 TTS 性能用例。审批等待时工具执行 0 次，批准并恢复后执行 1 次 |
| 独立 SQLite 恢复用例 | `cross_language` 和 `cross_language_denied` | 普通与受管会话均可恢复。已批准但未重新授权历史时返回失败，工具执行 0 次。两项在常规工作区测试中忽略，在安装包测试中显式运行 |

本地结果未覆盖 Linux、其他语言版本或 0.4.0 旧库到候选版的迁移。严格消费端检查已接入 Linux x64 的 SDK 工作流，远端结果另验。未发布新版本。
