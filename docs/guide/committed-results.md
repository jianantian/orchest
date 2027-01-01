# 断线后找回已提交的回答

从 [0.8.0](../releases/0.8.0.md) 起可用。仅适用于有权读取结果正文、且事先启用了持久 Session 的消费者。

只关心眼前一次运行时继续用[根结果](run-completion.md)。假如 A 执行时又送入 FollowUp B，主流可以只在 B 后结束。要在重启后找回两份输出，用 read_results 按事件位置读取已经确认的终态。它不需要模型、工具、写锁或恢复运行。

## 最短接入

保存宿主任务到 Session 地址的绑定。地址含存储域、会话名和实例，来自先前已核对的可靠输入回执 `receipt.address`。首次绑定可用 [Inspect](run-controls.md) 取得回执，或取会话检查报告中 observation 的相应三项。地址只用于检查身份，每次读取前仍须授权。不能让外部请求指定任意数据库文件。不要在同名会话重建后用新地址继续旧检查点。

下例中的 address 是先前绑定的地址，after 是该地址已处理到的序号，首次为 0。Rust 使用 `sqlite-session` 功能时可用 `SqliteSessionStore::open_reader(path).await?` 打开现有文件。自有后端直接传 SessionStore。

~~~rust
use orchest::session::{
    results::{read_results, CommittedResults, ResultQuery, ResultReadError},
    Address, SessionStore,
};

async fn catch_up(store: &dyn SessionStore, address: Address, after: u64)
    -> Result<CommittedResults, ResultReadError>
{
    let mut query = ResultQuery::new(address);
    query.after = after;
    read_results(store, &query).await
}
~~~

~~~python
from orchest import read_results

async def catch_up(path, address, after=0):
    session = {"sqlite_path": path, "session_id": address["session_id"]}
    page = await read_results(session, {"address": address, "after": after})
    if page["kind"] == "error":
        raise RuntimeError(page["error"])
    return page
~~~

~~~ts
import { readResults, type InputAddress, type SessionInteger } from "orchest-sdk"

async function catchUp(sqlitePath: string, address: InputAddress, after: SessionInteger = 0) {
  const session = { sqlitePath, sessionId: address.session_id }
  const page = await readResults(session, { address, after })
  if (page.kind === "error") throw new Error(page.error)
  return page
}
~~~

## 怎样消费

1. 读取 `(after, through]`。缺省 through 为本次快照已确认的最高事件位置。要重读固定区间，显式传入上次的 through。若只需要输入回执指向的第 N 条终态，可取 `(N-1, N]`，先确认状态是 completed、failed 或 cancelled。撤回回执也有 terminal 位置，那里没有执行结果。
2. 按 seq 递增遍历 results。用 `(address, seq)` 去重。start_seq 是最近一次 RunStarted，work_seq 是日志记录的工作起点，旧事件可能没有。恢复会跨启动，同一次启动也可完成多段工作。只按明确的输入关联分发回答，时间、启动次数和列表下标都不能替代它。
3. 将结果和返回的 through 一起持久化。无法原子写入时先幂等保存结果，再推进检查点。空页也可能覆盖了新事件。空页仅表示该范围没有执行终态，待审批或刚开始的工作可能仍在继续。一次读取无法证明今后没有新增工作。

| outcome.kind | 可以使用的字段 | 宿主处理 |
|---|---|---|
| completed | output 和 stop_reason | 保留 JSON，包括 null。检查 MaxTokens 等停止原因、结构、授权、引用及业务版本 |
| failed | failure_kind | 只返回分类，不导出原始错误 |
| aborted | cancel_reason | 分类可能为空，不能推定人为取消或外部写入已撤销 |

Rust 按 ResultOutcome 枚举匹配。Python 与 Node 使用表中字段。Node 对超出安全整数范围的整数使用十进制字符串，包括输出中的大整数。精确业务 ID 宜从源头使用字符串。输出本身可能含隐私，避免将整页写入普通日志。

## 重连时如何选择读取范围

假设同一已授权任务在断线期间完成了十轮，宿主只保存了断线前的检查点。用原地址和该检查点作为 after，一次读取当前已确认范围。若只允许读取至已知位置，显式传入 through。逐条按地址与 seq 保存和分发，整页处理成功后再推进检查点。中途退出时可从原检查点重读，已保存的结果按同一键去重。

0.8.0 的文件 SQLite 每次读取都会重新加载会话历史。0.9.0 在无需审批账本时省去完整消息历史的投影，仍会检查查询范围外的损坏记录。把同一段结果拆成多次查询会重复这部分工作。结果正文较大时还需考虑单次返回体积和授权范围。可用[独立消费者](../../examples/sdk-maturity/readback/README.md)对照批量和逐条补读的开销。

同一长会话仍有前台操作时，建议在重连或工作完成后按需批量补读。已有读取在途时，合并同一授权范围内的重复通知，等这页处理完再从已确认位置追赶。收到用户取消请求时立即通过运行句柄发起取消，无需等补读返回。独立读取连接仍可能增加接纳、取消和恢复的等待时间，避免连续查询空页。

## 失败和能力边界

- invalid 表示区间倒置或绑定请求格式不正确。stale 表示存储域、实例或目标会话不匹配。unsupported 表示无法确认实例身份。停止推进旧检查点。
- unconfirmed 表示缺少确认位置或请求超出已确认部分。即使已经观察到输出也不能交付。等待后端确认后重试，不主动 flush。read_conflict 表示获取一致快照失败，也可能是后端没有可用读者。
- 沿用检查错误码区分存储或会话不存在、权限、损坏、版本和存储故障。失败时没有部分结果。不要通过自动创建数据库、重跑模型或重放工具恢复正文。
- Rust 后端必须通过 SessionStore::input_snapshot 提供同一实例的有序事件及已确认位置。文件 SQLite 的保证限于进程崩溃后已提交事务的恢复。Python 与 Node 使用本地 SQLite 只读连接。普通检查与输入回执仍不返回正文。
- 区间限制返回内容。当前实现仍读取整份快照并从头重建所需前缀。补读无法找回入账前已截断的日志或已删除的原件。

参见[同一数据库的三端测试](../../crates/orchest/tests/committed_results.rs)和[验证记录](../iteration/sdk-productization/issues/018-committed-results/verification.md)。

## Rust 宿主已有 SQLite 时

0.8.0 的 sqlite-session 和 session-evidence 共用可选的 rusqlite 0.39。已验证 SQLx 0.9.0 与其共同解析到 libsqlite3-sys 0.37.0。用 `cargo tree -i libsqlite3-sys` 核对实际消费者。只在需要内置存储时开启对应功能。宿主已有业务库时，保持原有业务表、Session 文件与证据文件的归属和访问边界。

直接锁定 rusqlite 0.31 或其他不兼容原生链接的程序，需要先统一驱动及锁文件，或继续使用自有 SessionStore。已发布的 0.7.0 仍用旧驱动。此次调整无需迁移表结构。升级前可在隔离副本测试恢复和未决操作，副本的存储域可能不同，不要沿用原文件的地址。见[兼容性记录](../iteration/sdk-productization/issues/019-sqlite-compat/spec.md)。
