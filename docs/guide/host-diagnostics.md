# 宿主怎样排查一次运行

[可执行示例](../../examples/rust/resilience/host_diagnostics.rs)使用公开 Rust SDK 0.8.0。它创建临时 SQLite 会话和独立证据库，用本地适配器演示四次根运行。无需密钥或外网请求。

```sh
cargo run -p orchest --features session-evidence,sqlite-session --example host_diagnostics
cargo test -p orchest --features session-evidence,sqlite-session --example host_diagnostics
```

在独立 Rust 项目中，可将示例复制到 `src/main.rs`，使用以下依赖运行 `cargo test` 和 `cargo run`。

```toml
[dependencies]
orchest = { version = "=0.8.0", features = ["session-evidence", "sqlite-session"] }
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

## 从任务追到调用，先核对准入归属

最短接入只需在宿主适配器拿到 `ModelAttempt::current()`，把这次尝试随**首次获准调用**一起保存。无需为统计开通全文采集或 ATIF 导出。宿主先固定任务、执行、工作区版本和调用的账户范围。SDK 的 `run_id` 与宿主执行 ID 分开保存。

| 宿主观察到的事实 | 保存与处理 |
|---|---|
| 提出候选调用 | 可按需记录尝试 ID、候选调用 ID 和拒绝类别。适配器外部调用可能没有 SDK 身份 |
| 新准入 | 在创建宿主调用的同一事务保存归属，保留原有幂等键。可在调用行上加可空关联，或写关联表 |
| 返回已有调用 | 保留最初获准的归属。新尝试只引用已有记录，不能继承旧成功、改写费用或据此重发 |
| 已知拒绝、额度不足 | 记录原因，不生成获准调用。若准入写入结果未知，先按原键查证 |
| 已准入后取消、超时或结算未确认 | 保留待核对，依赖宿主发送与结算凭证关闭。观察到尝试结束、失败或没有用量都不能证明未收费 |

例如重建适配器后序号从零开始，可能再次提出同一 `call_id`。若只按候选 ID 连接历史，两次尝试都会读到同一份账单。先定位账单对应的获准调用，再核对原尝试、执行及任务范围。一个尝试可以引起多次传输，传输重试和 SDK 重新调用适配器分别统计。不要将 `ordinal`、时间邻近或 token 数相等当成关联键。

### 从模型返回追到生效

普通尝试列表用 `authorize_attempts()`。它只暴露开始和结束元数据。要核对某个失败类别或 Hook 改写，受信任的 Rust 宿主才使用 `EvidenceSession::read`。后者读取绑定实例的详细证据，可能包含另行授权采集的内容，不能直接转给前端。使用同一存储域、实例、运行、worker 与尝试检查来源，重读前核对实例和权限。只开放列表权限时，应如实保留细节缺口。

1. 从 `AttemptStarted` 查用途、步骤与重试序号。`AdapterFailed` 描述适配器暴露的类别，宿主脱敏后上游错误可能只剩 `Other`。`TransportSent` 仅表示有发送观察，不能据此统计所有网络请求。
2. `AdapterReturned` 后看 `AfterModel` 的处理结果。检查 `SessionEvent` 和同一 worker 的 `SessionDurableThrough`，用 `verify_event` 验证原始引用。用[已提交结果](committed-results.md)另查各段终态。同一步重试、多个回答、摘要尝试都可能打破一一对应，证据不足时只报告可确认的层次。
3. 压缩摘要单独归因。核对 `CompactionApplied`、持久化位置和可得的上下文来源。摘要消耗可以成立，即使最终没有替换上下文。
4. 证据库和会话分别确认。队列掉队、过期、撤权、恢复或读取超时都可能让复查不完整。将复查放到运行关键路径之外，给读取设置范围和等待上限。缺口不能撤销已确认结果，不能授权重新执行。

[公开消费者测试](../../crates/orchest/tests/model_attempt/attribution.rs)验证超时分类、重试、改写、只读重开与撤权。[凭证反例](../../crates/orchest/tests/model_attempt/receipts.rs)验证重复、迟到和归属冲突。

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

上面的本地示例只累加 `ModelCallCompleted` 报告的费用。会话预算、尝试元数据和流式增量不再相加。缓存计数都是零时，SDK 可能未收到读数，不能推断为明确未命中。缺价计数仅覆盖已有完成用量的调用。失败、取消、摘要和子运行还可能产生其他费用，实付以独立账单核对为准。

宿主按同一批任务聚合全部根运行，包含返工和失败。示例假定验收一项，算出的 0.02 美元是每项合格交付可确认的费用小计。未验收任何交付、重复或缺失运行身份、没有任何报价时，单价返回 null。数值均为测试输入，不能用于估计线上收益。

做实际交付分析时，先固定任务批次和验收版本。首过率按首次提交即合格的任务数除以全部任务数计算。累计费用按同批所有已确认账单去重求和，包含失败、取消、返工、摘要和辅助判断，再除以合格交付数。同时列出待核对调用数、缺价项和统计截止位置。没有合格交付或没有已知金额时不报单价。若凭证迟到或更正，按原调用更新并保留前次统计依据。已有账单覆盖的范围不要再叠加 SDK 报价。详见 [P3.3 接入验证](../iteration/sdk-productization/issues/021-attribution/verification.md)。

## 失败诊断与恢复

[0.9.0](../releases/0.9.0.md) 新增，0.8.0 尚无这些字段。Rust 从主事件流读到 EOF 后检查
`handle.outcome()`。Python 和 Node 检查 `await run.wait()` 的
`run_failed` 分支。已有的 `kind` 仍描述运行结果，`diagnostic` 是可选的原因证据。
旧事件和缺少证据的失败可能没有这个字段。子运行及重启前的失败不能代替最终根结果。

### 模型请求

Rust 显式绑定 Messages 或 Responses 后，可在 `ModelError::diagnostic()` 读取分类。
拉取流的致命 `StreamEvent::Error` 在 `error.diagnostic_metadata["model_failure"]`
提供同一内容。运行事件和根结果额外标记 `source`，例如

```json
{"source":"model","stage":"http","status":400,"category":"invalid_request_error","parameter":"temperature","retry_after_secs":null}
```

- `transport` 表示未取得响应，`timeout` 表示请求或读取超时，`http` 表示 HTTP 拒绝，`stream` 表示响应流损坏或上游报错。流错误的状态可能是兼容映射，按阶段区分。
- 仅识别固定类别和参数。优先采用已知的 `error.code`，其次为已知的 `error.type`。不会从错误文本猜测参数。读取拒绝正文最多 16 KiB、1 秒，失败时仍保留状态与合法的 Retry-After 秒数或 HTTP 日期换算结果。
- `model_retry` 描述一次失败尝试。已启用的重试策略可能使用 429 的延迟提示。不要据此另发重复请求。需要自行控制重试时关闭 SDK 重试策略。
- 宿主可按授权筛选诊断供下一次请求使用。诊断不会自动写入对话、Session 事件或自动反馈汇总。其他预览事件、原始参数和自定义适配器文本仍应作为敏感数据处理。

### 工具批次

如果模型已返回完整的工具调用，但运行时在派发前拒绝了这一批，宿主可以从
`run_failed.diagnostic` 取出纠正依据。例如第二项的 `n` 不符合工具声明时，可能收到

```json
{"source":"tool_batch","category":"invalid_arguments","call_index":1,"tool":"record","schema_path":"/properties/n/type","executed":false}
```

`call_index` 从零开始，指向本轮工具调用序列。整轮停止原因冲突时没有索引。
`tool` 仅来自已暴露的注册工具。宿主应给工具和 schema 属性使用可公开的名称。
`schema_path` 指向注册的 JSON Schema，不含参数值、调用 ID 或动态输入键。
不能安全定位时返回 `null`。错误类型还包括选择约束、禁用并行、标识缺失或重复、
名称缺失、schema 无效和工具不可用。单个不可用工具仍走原有的可恢复工具结果路径。
协议解析在形成完整批次之前失败时，可能只有模型流诊断。

`executed: false` 只代表被拒绝的这一批完全没有派发。先核对先前的
[已提交结果](committed-results.md)和外部副作用，再决定要补做哪项。可将筛选后的
分类、工具名和路径作为下一轮输入交给 agent，也可以交由人工处理。
SDK 不会根据这份诊断自动重新提交批次。

Rust 封装层要显式保留诊断，才能让上层使用。只取 `error` 字符串会丢失这些字段。

```rust
if let orchest::run::RunOutcome::Failed { diagnostic, .. } = handle.outcome()? {
    match diagnostic.as_deref() {
        Some(orchest::events::RunDiagnostic::ToolBatch(batch)) => {
            // 只向授权的纠正流程提供 batch.category、batch.call_index 等字段。
        }
        Some(orchest::events::RunDiagnostic::Model(request)) => {
            // 按 request.stage 和本次请求的结果决定后续处理。
        }
        _ => {} // 未知原因或旧事件
    }
}
```

升级时，构造 `ModelRetry`、`RunFailed` 或 `RunOutcome::Failed` 的 Rust 代码需要
为没有证据的事件补 `diagnostic: None`，完整解构时可用 `..` 忽略新增字段。
[完整验证示例](../../crates/orchest/tests/tool_rejection.rs)覆盖拒绝、回执保留和同一会话修正。
