# 宿主怎样排查一次运行

[可执行示例](../../examples/rust/resilience/host_diagnostics.rs)使用公开 Rust SDK 0.6.0。它创建临时 SQLite 会话和独立证据库，用本地适配器演示四次根运行。无需密钥或外网请求。

```sh
cargo run -p orchest --features session-evidence,sqlite-session --example host_diagnostics
cargo test -p orchest --features session-evidence,sqlite-session --example host_diagnostics
```

在独立 Rust 项目中，可将示例复制到 `src/main.rs`，使用以下依赖运行 `cargo test` 和 `cargo run`。

```toml
[dependencies]
orchest = { version = "=0.6.0", features = ["session-evidence", "sqlite-session"] }
async-trait = "0.1"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
tempfile = "3"
tokio = { version = "1", features = ["macros", "rt-multi-thread", "sync"] }
```

## 从交付追到派发

1. 宿主私下保存交付、会话实例和根运行 ID 的对应关系。在启动和恢复时显式绑定证据，按存储实例隔离证据库。示例为每次运行新建会话，便于测试。
2. 排空主事件流，再读 `outcome()`。按 `RunStarted` 关联模型步骤、模型和工具重试。单独记录根结果和停止类别。仅有正常结束不能证明宿主验收通过。
3. 通过 `authorize_attempts()` 读取元数据，用尝试 ID 关联开始和结束。向外只报告步骤、序号、用途和结果。示例按每页一条测试，空页仍跟随游标。生产中应增大页长、限制读取工作量，在超过限制时标记缺证。
4. 读取 `inspect_session` 的一致快照。先核对会话与运行，再按运行起始序号筛选调用。`pending_dispatches` 中的序号标识已派发、尚无结果的调用，由宿主按原有业务身份核对。禁止因缺少结果直接重放。空数组表示这次检查未发现未决派发，`null` 表示无法确认。旧运行须保留当时快照。
5. 发生重启、证据丢弃、过期、无效记录、读失败或计数不匹配时，`evidence_gap` 会提示复查。没有观察到缺口也不能证明供应商账单完整。`unsettled_usage` 来自会话检查，之前未结算的步骤也可能使其为真。

日志采用允许字段名单。不要直接序列化原始事件、错误、请求、工具参数、业务标识或整份检查结果。运行 ID 仍可用于关联，宿主应限制访问并管理留存。

## 费用口径

| 本地场景 | 观察到的尝试 | 可以确认的费用 |
|---|---|---|
| 429 后成功 | 同一步失败一次、重试一次并返回 | 返回报告 0.02 美元，读缓存 8、写缓存 2 个 token。失败尝试费用未知 |
| 成功但未报价 | 返回一次 | `known_usd` 为 null，`missing_prices` 为 1 |
| 适配器失败 | 失败一次 | 无完成用量，需核对 |
| 模型调用中取消 | 取消一次 | 无完成用量，需核对 |

只累加 `ModelCallCompleted` 报告的费用。会话预算、尝试元数据和流式增量不再相加。缓存计数都是零时，SDK 可能未收到读数，不能推断为明确未命中。缺价计数仅覆盖已有完成用量的调用。失败、取消、摘要和子运行还可能产生其他费用，实付以独立账单核对为准。

宿主按同一批任务聚合全部根运行，包含返工和失败。示例假定验收一项，算出的 0.02 美元是每项合格交付可确认的费用小计。未验收任何交付、重复或缺失运行身份、没有任何报价时，单价返回 null。数值均为测试输入，不能用于估计线上收益。
