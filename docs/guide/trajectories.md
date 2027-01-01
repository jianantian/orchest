# 用 Orchest 积累 ATIF 轨迹

从 [0.8.0](../releases/0.8.0.md) 起，为 Rust 依赖启用 `atif` 即可使用。生成和保存 [ATIF v2.0](https://atif.harborframework.com/spec/v2.0) JSONL 都在进程内完成，正常运行不会自动写文件。可运行的[公开接口测试](../../crates/orchest/tests/trajectory.rs)覆盖临时会话和单次调用，[SQLite 示例](../../examples/atif/src/main.rs)覆盖持久会话。

## 选择记录来源

一份文档包含一条轨迹。宿主先分配不含业务信息的稳定标识 `id`，使用 1 到 64 个 ASCII 字母、数字、下划线或连字符。不同产品共用存储时应统一分配或分区。下面的片段共用以下导入。

```rust
use orchest::trajectory::{CompletionDisclosure, Disclosure, Trajectory};
```

### 持久会话，例如 galac

从已授权的[补读结果](committed-results.md)取得地址和已确认上界。用同一实例和固定上界重建历史，能保留一次启动中先后完成的多个回答。

```rust
let doc = Trajectory::committed(
    id, store, &results.address, results.through, &Disclosure::default(),
).await?;
```

`store` 是 `&dyn SessionStore`。SDK 核对存储、会话实例和连续序号，读取 `1..=through` 的前缀。进程需要有权读取整个快照，包括上界以后的内容。标记为 `committed` 只说明源记录已经确认。业务交付是否通过另由宿主记录。

### 带历史的临时运行，例如 Motif

每次运行使用独立的内存存储。启动前执行前两行配置，把更新后的配置传给原有的 `AgentRun::start_with_messages`。消费完事件并等待运行结束后，在释放存储之前读取观察位置。

```rust
let store = std::sync::Arc::new(orchest::session::InMemorySessionStore::new());
let config = config.with_session_store(store.clone(), session_id);
// 在这里照常启动并等待运行结束。
let report = orchest::session::inspection::inspect_session(&*store, session_id).await?;
if let Some(position) = report.observation {
    let doc = Trajectory::observed(id, &*store, &position, &Disclosure::default()).await?;
    doc.archive(private_dir).await?;
}
```

标记为 `observed` 的轨迹只说明本次看到的内容。Session 扩展 `org.orchest.session` 中，历史回答的 `step_start` 为空，本轮步骤中的回答带步骤起始序号。统计新生成时不能只数 agent 消息。步骤序号也不能当作计费凭据。

### 单次调用，例如 Murmur

在业务解析前记录同一次调用的请求和结果。即使模型返回错误也可以生成轨迹。归档错误交给单独的重试路径处理，应用继续处理原始 `result`。

```rust
let result = orchest::atomic::complete(adapter, request.clone()).await;
let document = Trajectory::completion(id, &request, &result, &CompletionDisclosure::default());
```

`org.orchest.atomic` 标出 `returned` 或 `failed`。失败没有虚构的回答。每次外层调用使用不同标识。内部网络重试、用量和费用不能从这个结果推算。内存记录在进程退出前需要另行保存。

## 保留哪些内容

默认保留角色、顺序、可证实的边界和缺口。结构本身也可能敏感。要积累可以复查回答质量的样本，应先取得授权并选择需要保留的文本。

- 会话用 `let mut allow = Disclosure::default();`。向 `allow.text` 加入消息序号会保留该位置全部普通文本块。可靠输入选纳入位置，单独接纳不会产生用户消息。
- `allow.tools` 按名称放开范围内同名工具的动作。要包含已关联的完整返回值，还需把结果序号加入 `allow.outputs`。返回值可能含敏感业务数据。未知效果保留未知，不能据此重派工具。
- 单次调用用 `CompletionDisclosure` 分别打开 `system`、`user`、`response`。SDK 不导出独立的推理块、调用参数和底层模型错误。获准的正文和结果原样保留，SDK 不做内容脱敏。

## 如何长期保存

将 `doc.as_jsonl()` 作为一个完整对象交给现有存储，或调用 `doc.archive(private_dir).await?`。后者要求已有的宿主私有目录，首次发布为 `<id>.atif.jsonl`，返回 `Created`。相同字节重试返回 `Unchanged`。同名不同内容返回 `TrajectoryError::Conflict`，不覆盖已有文件。保存失败只重试文档写入。文件发布与会话提交互相独立。

宿主在私有索引中关联产品、任务版本、源实例与范围、披露策略版本、文档标识及验收结果。范围或授权变化时创建新版本，撤权时处理旧文件、索引和副本。连续前缀和分叉可能包含同一段历史，分析时按来源去重。将每份文档独立保存，直接拼接文件会重复元数据。恢复执行仍使用原生会话。

## 换一位接手方时

先由宿主核对当前任务、接手权限和未决操作。上次成功回答之后可能又派发过工具，旧轨迹看不到归档上界以后的变化。对照现在的 Session 检查结果和外部操作记录，效果未知时先对账。

如果接手方只需一项业务事实，优先使用能核验当前版本的已有记录。已经保存了获准轨迹时，宿主可以借助私有索引找到对应来源实例、上界和工具结果位置。确认披露与接收权限仍有效、记录完整且版本仍匹配，再把所需字段作为[当前材料](context-management.md)传入。默认轨迹没有正文。如果材料缺失，回查可信来源或停止。

[维护通知示例](../../examples/sdk-maturity/README.md#换进程交接维护通知)在新的授权会话里只提供排期字段。需要继续原工作时，仍按原会话的授权和观察值恢复。
