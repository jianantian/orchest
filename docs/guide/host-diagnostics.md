# 宿主怎样排查一次运行

[可执行示例](../../examples/rust/resilience/host_diagnostics.rs)使用公开 Rust SDK 0.7.0。它创建临时 SQLite 会话和独立证据库，用本地适配器演示四次根运行。无需密钥或外网请求。

```sh
cargo run -p orchest --features session-evidence,sqlite-session --example host_diagnostics
cargo test -p orchest --features session-evidence,sqlite-session --example host_diagnostics
```

在独立 Rust 项目中，可将示例复制到 `src/main.rs`，使用以下依赖运行 `cargo test` 和 `cargo run`。

```toml
[dependencies]
orchest = { version = "=0.7.0", features = ["session-evidence", "sqlite-session"] }
async-trait = "0.1"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
tempfile = "3"
tokio = { version = "1", features = ["macros", "rt-multi-thread", "sync"] }
```

## 在准入前关联宿主调用（Rust 0.7.0）

使用 0.6.0 正式包时请跳到下一节。自 0.7.0 起，Rust 适配器可在 `ModelAdapter::complete` 内取得当前尝试，无需 Session、SQLite 或额外事件订阅。例如在宿主创建 `call_id` 后、检查额度前，取出以下关联字段，随宿主的准入记录一起保存。

```rust
use orchest::run::ModelAttempt;

let correlation = ModelAttempt::current().map(|attempt| {
    (attempt.run_id, attempt.attempt_id, attempt.purpose)
});
```

- 用 `attempt_id` 关联可选证据里的同名字段。普通步骤和压缩摘要各有自己的 ID。同一步重试会换 ID，恢复或监督重启可能重复步骤和序号。子运行保留自己的运行 ID。
- 该值只在运行适配器的异步调用范围内可见。直接独立调用返回 `None`。在同一调用内转交给下层适配器可沿用它。另起任务前显式复制，跨队列时由宿主决定如何传递。
- 保留宿主的调用 ID 和幂等键。一次适配器尝试可能在本地被拒绝，也可能发出多次请求。已开始的尝试甚至可能在进入适配器前被取消。按独立的发送与结算记录核对，缺少记录时保留未知状态。
- 若准入后结算未确认，先按原调用 ID 核对。重放模型调用可能产生重复费用。脱敏错误时，只有宿主确认可重试的安全类别才应传递给重试策略。不要导出原始错误、请求正文或凭证。

[独立消费者测试](../../crates/orchest/tests/model_attempt.rs)覆盖并发、拒绝、重试、取消与未确认结算。Python、Node 的事后诊断入口保持不变。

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
