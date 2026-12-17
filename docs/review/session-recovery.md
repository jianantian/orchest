# 会话恢复四阶段联合复查

2026-12-18 · [合并提交](https://github.com/jianantian/orchest/commit/7eefdda075d5a91788bb8f4c126ff7e6361abe83)

复查基线为 [PR #423 的最终提交](https://github.com/jianantian/orchest/tree/1d0c57dd0baa360ad9cfac282e14edad54129a9b)。四阶段共 27 个实施 issue，每项均有 spec 和 plan。按[原设计](../todo/session-compaction-and-recovery.md)复核实际恢复路径、失败处理与跨语言行为。合入主线与[公开发布](../releases/0.3.0.md)分开记录。

## 从一次中断判断下一步

| 阶段与合并记录 | 源码与验收 | 本轮复查结果 |
|---|---|---|
| [上下文压缩 #398](https://github.com/jianantian/orchest/pull/398)，#393–#397 | [运行时](../../crates/orchest/src/run/compaction.rs) · [验收](../archive/iteration/context-compaction/verification.md) | 持续指令独立重放，压缩保留完整工具组和待纳入更正。检查普通请求及摘要各自的窗口，失败不提交候选历史。重开 SQLite 后的实际模型输入与已提交投影一致。 |
| [会话检查 #405](https://github.com/jianantian/orchest/pull/405)，#399–#404 | [快照](../../crates/orchest/src/session/inspection/snapshot.rs) · [验收](../archive/iteration/session-inspection/verification.md) | 只读检查可与写者共存，区分可读位置和耐久位置。条件接管重查实例和位置。同名同长度重建使旧观察失效。开放步的未确认用量保留核对标记。 |
| [可靠输入 #414](https://github.com/jianantian/orchest/pull/414)，#406–#413 | [输入持久化](../../crates/orchest/src/session/input/persistence.rs) · [验收](../archive/iteration/reliable-input/verification.md) | 同一实例内按提交 ID 和内容判重。接收、纳入及终态分别记录。更正等到工具组闭合后纳入，后续输入等原工作结束。提交、撤回竞争和进程强杀均覆盖。 |
| [持久审批 #423](https://github.com/jianantian/orchest/pull/423)，#415–#422 | [接管与派发](../../crates/orchest/src/run/approval.rs) · [验收](../archive/iteration/durable-approval/verification.md) | 先持久化等待再通知。答复不启动模型或工具，答复后须重新检查。批准后、派发标记后、外部成功后、结果落盘后强杀，恢复新增调用分别为 1、0、0、0。 |

## 跨阶段检查

- **等待期间收到更正**。在 [group_before_correction](../../crates/orchest/tests/durable_approval.rs) 中，先提交后续输入，再提交更正。批准后只执行原有效调用。模型先看到 B、D 两项配对结果和更正，后续输入另起工作。更正不能用于撤销旧批准。
- **写权和观察位置**。普通恢复不能消费持久等待。审批检查用带时钟的 [approval::inspect](../../crates/orchest/src/session/approval/report.rs)，一般会话检查保守返回 unconfirmed。批准前的观察无法继续批准后的调用。派发标记耐久但结果缺失时须由宿主核对外部操作。
- **重放稳定性**。联合回归发现 [mixed_prefix_is_idempotent](../../crates/orchest/src/session/approval/tests.rs) 偶发因独立补写的时间戳相差 1 毫秒失败。现逐项比较已持久前缀的全部字段，补写部分比较序号和事件内容，并比较最终投影。修正仅影响测试，独立重复 100 次通过。
- **三端协作**。[安装包测试](../../crates/orchest/tests/approval_recovery.rs)使用同一个文件 SQLite。Rust 创建等待，Python 独立答复，Node 重新注册工具并接管。三端等待、批准和结算报告一致。读报告无需持有参数文件。

## 验证与边界

本地 macOS arm64 对最终提交运行 WORKFLOW.md 四项门禁。以下专项命令覆盖 9 个集成测试目标和 4 个单元测试模块，顶层合计 25 个集成测试和 19 个单元测试通过。子进程输出不重复计数。跨语言测试需要隔离安装包，按[第四阶段复现说明](../archive/iteration/durable-approval/verification.md)单独执行。

```sh
cargo test -p orchest --features sqlite-session,session-evidence \
  --test context_compaction --test session_inspection --test reliable_store \
  --test reliable_input --test reliable_recovery --test approval_store \
  --test approval_dispatch --test durable_approval --test approval_recovery
cargo test -p orchest --features sqlite-session,session-evidence --lib -- \
  session::approval session::input session::inspection run::compaction
```

- 只启用 session-evidence 时，多项依赖 sqlite-session 的测试会显示 0 项。复现时保留两个特性。常规工作区测试和以上专项测试有重叠。
- 本轮验证了受控模型输入和文件 SQLite 的进程恢复。真实模型摘要质量、断电、网络文件系统和第三方服务的恰好一次语义均未验证。外部用量与未知副作用仍由宿主核对。
- 宿主按[能力声明](../../crates/orchest/src/capabilities.rs)分别判断检查、条件接管、可靠输入和持久审批。启用审批前升级所有日志读取端，配置授权域、策略及工具版本、可靠时钟和受保护的参数目录。实际参数以明文文件保存，宿主负责访问控制、保留与清理。
- 原复查基线仅有相邻阶段组合验证。后续 [#424](https://github.com/jianantian/orchest/issues/424) 增加了[同会话端到端测试](../archive/iteration/session-recovery-e2e/prd.md)，从首次压缩、重开和离线更正，经跨语言审批继续到再次压缩。恢复范围仍限工具首次派发前的审批。
