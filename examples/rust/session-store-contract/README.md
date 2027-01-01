# 宿主如何验证自己的 SessionStore

这是一个只用于开发的 Rust 测试库，使用 Orchest 的公开接口。它不随运行时发布。**检查会创建和删除会话，只能连接隔离测试库。** 每个检查使用一份空库。两个句柄代表不同客户端，必须指向同一存储与授权域。

## 先选所需保证

| 宿主需要什么 | 可选路径 | 验收边界 |
|---|---|---|
| 从已有对话开始一次新运行 | 不配置存储，用 start_with_messages | 业务历史不提供 SDK 的观察位置、审批和派发记录 |
| 进程内继续同一会话 | InMemorySessionStore | 可条件恢复，不支持可靠输入和跨进程恢复 |
| 本机重启后继续处理 | 文件 SQLite，启用 sqlite-session | 验证写租约、原子日志、持久收据和未结派发 |
| 对接宿主数据库 | 实现 SessionStore，按需实现 SessionReader | 先验证普通日志，再逐项启用能力。后端自行保证跨客户端互斥 |

galac 当前从业务记录重建历史，可以保留现有接入。只有需要恢复同一次运行时才绑定 SDK 会话。宿主负责业务身份和授权映射。启用前检查 AgentConfig::capabilities()，对必需项使用 require，不能在条件恢复失败时静默换成普通恢复。

## 跑参考测试

在 Orchest 仓库根目录执行以下命令。第一条验证工作区，第二条在隔离目录使用注册表的精确版本，需相应版本已发布或已配置候选镜像。

```bash
cargo test --locked -p orchest-session-contract --test contract
examples/rust/session-store-contract/verify-package.sh 0.5.0
```

对本地打包镜像，可在第二条命令末尾加上 `--offline --config /absolute/path/to/mirror.toml`。脚本单独建立编译目录，不复用工作区二进制。

## 接入另一种存储

把这个目录作为开发依赖，路径按本地检出位置调整。宿主和测试库必须使用同一来源和版本的 orchest，否则 Rust 会视为不同的 trait。使用注册表依赖的宿主也可直接将 [src/lib.rs](src/lib.rs) 作为集成测试模块复制到 tests/support 下，开发依赖需包含 async-trait、tokio 的 sync 和 time 特性。

```toml
[dev-dependencies]
orchest-session-contract = { path = "../orchest/examples/rust/session-store-contract" }
```

在 [tests/contract.rs](tests/contract.rs) 中替换 open 函数，或直接调用下面的检查。测试成功返回 Ok，后端错误向上传递，契约不符触发断言。检查必须与实际能力逐项对应。

1. **日志**。check_log 验证批中跳号时整批拒绝、重复序号、范围读取、点读、会话隔离和幂等删除。append 成功表示有序接纳。flush 后才允许依赖进程退出后仍然可读。
2. **条件恢复**。check_guarded 验证第二个写者被拒绝，末序号改变和同名同长度重建都会导致旧观察位置失效。过期恢复不能执行模型或写入日志。新观察位置应恢复成功且只调用一次模型。只读检查可单独实现 SessionReader。
3. **可靠输入**。不支持时用 check_unsupported 验证明确拒绝。声明支持则用 check_reliable 检验持租约时写入和删除被拒绝、同 ID 同内容去重、异内容冲突和旧实例地址失效。会话观察位置随日志增长而过期，输入地址在同一实例内保持有效。
4. **崩溃恢复**。子进程调用 stage_crash，在独立位置保存地址，持有写租约直接退出。父进程重开数据库并调用 check_reopened。测试列表里的 child_after_flush 由两个父测试显式运行，通过指定退出码确认到达故障点。重试不得多写，只有派发记录的操作保留未决，外部系统由宿主对账。

[独立文件示例](tests/support/mod.rs) 在私有临时目录使用两种锁。短事务锁保护整个 JSON 文件的读改写，运行租约跨越多次事务，删除也必须竞争租约。通过同目录临时文件同步并原子替换数据。实例标识在创建时生成，重开保留，删除再建时更换。

示例仅适用于受控的小型本地测试，假定短 ID、单一授权域和协作式文件锁。没有验证断电、跨节点隔离、网络分区、容量或真实外部服务。子进程测试构造派发日志，不调用真实工具。需要审批接管和外部效果的端到端回归时，另跑 [审批恢复测试](../../../crates/orchest/tests/approval_recovery.rs)。
