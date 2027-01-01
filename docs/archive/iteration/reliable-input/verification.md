# 可靠输入验收记录

[阶段 PRD](prd.md) · [Rust](../../../guide/quickstart.md) · [Python](../../../guide/sdk-python.md) · [Node](../../../guide/sdk-typescript.md)

## 保证边界

本阶段验证文件 SQLite 在进程退出后的可恢复性。SQLite 的 append 在事务提交后返回，因此“append 后”和“flush 后”都可能已耐久。用独立的延迟后端验证可读但不能证明耐久的情形。测试不推断断电、磁盘损坏、网络文件系统或第三方服务的保证。

提交只接受用户文本和内联媒体，不保存外部引用。InputV1 的接收事实包含内容和 SHA-256 校验值。工作起点与启动位置分别记录，后续输入的纳入事件本身就是新工作的起点。按 ID 的投影仅在内存存在，每次重新打开均从完整事件重建。宿主需按会话保留期管理原始内容、配置访问权限并保存请求 ID。

## 对应退出标准

| 验证 | 用例和观察结果 |
|---|---|
| 1. 提交身份 | #406–#409。retry_before_liveness、attachment_identity_and_order、exclusive_and_restart、concurrent_submit_and_withdraw 验证语义冲突、重建后地址失效、同一 ID 可在新实例使用、并发同义命中同一序号和重复撤回。 |
| 2. 强制退出 | #408、#413。hard_exit 等待子进程命中指定位置，另一个进程写入得到 Busy，强制终止后重开同一数据库。先查询再按原 ID 重发，观察位置不变。四个位置详见下表。 |
| 3. 实际请求与竞争 | #410、#411。blocked_tool_group 在第二个工具尚未返回时交错提交 next-z、z、next-a、a。第二个请求的尾部为同一组两个工具结果、User z、User a。第三和第四个请求分别以 next-z、next-a 结尾。原工作终态早于 next-z 的起点，后者终态又早于 next-a 的起点。correction_wins_then_terminal_wins 验证先接收则继续，先结束则拒绝新的更正。 |
| 4. 结算与恢复 | #407、#410、#411、#413。every_prefix_rebuilds 逐前缀序列化重建，压缩删除原消息仍保留身份。retry_does_not_duplicate_turn 的后两次模型请求相同，日志只有一个更正。cancellation_retains_queue_until_resume 分别强制失败和取消，显式 resume 才处理队首。撤回先行与纳入先行分别验证，纳入后保留历史。 |
| 5. 三语言 | #412、#413。sdk_submission、Python test_async_run.py 和 Node async-run.test.cjs 读取[同一夹具](../../../../crates/orchest/tests/fixtures/sdk-runtime-events.json)。安装包在活动运行中测试离线写者忙、同义重发、异义冲突、撤回和离线查询。内存拒绝、延迟刷盘及未确认终态用 Rust 后端验证。 |

## 故障矩阵

| 父进程终止子进程的位置 | 重开后的提交状态 | 原 ID 重试与继续 |
|---|---|---|
| SQLite 接收事务已提交，append 尚未返回 | accepted | 重发没有追加，再显式继续 |
| flush 已完成，调用方尚未收到回执 | accepted | 同上 |
| 纳入已确认，模型尚未返回 | included | 继续时可再次读到用户消息，原始纳入事实仍只有一条 |
| 成功终态已提交，尚未推进队首 | completed | 只重查原终态，不重新调用模型 |

[恢复测试](../../../../crates/orchest/tests/reliable_recovery.rs)中的 uncertain_prefix_and_conflict 单独注入序号冲突、接收刷盘失败和终态刷盘失败。查询和重发不增加刷盘次数。终态未确认时没有第二项纳入，模型调用次数为一。discarded_unconfirmed_tail 丢弃未经确认的尾部后查询返回 missing，原 ID 可重新接收。已确认的提交不能按此方式丢弃。

## 本地复现

macOS arm64，Rust 1.99.0、Python 3.14.5、Node 26.0.0。安装包为本地构建。远端 Linux、macOS 发布矩阵由 PR CI 独立验证。此次不调用收费模型或外部工具服务。

```sh
cargo test -p orchest --features sqlite-session --test reliable_recovery --test reliable_store --test reliable_input --test session_inspection
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
bash scripts/lint-check.sh
npm run typecheck
npm run build:types
```

专项测试 17 项通过。工作区测试 1,474 项通过，7 项忽略。两组测试有重叠，不能相加。Clippy、格式、仓库 lint、类型检查、声明生成、事件名称和 46 个事件变体检查通过。另以 session-evidence 特性运行 Clippy 和测试，以拒绝警告模式构建工作区 API 文档。

按 [verify-orchest](../../../../.agents/skills/verify-orchest/SKILL.md) 在空目录启动 extended 验证，执行 doctor、restart、session、approval、discovery、python 和 model-routing，最后 cleanup。隔离安装的 wheel 通过 52 项，跳过 1 项。安装后的 npm 包通过 41 项，跳过 1 项。六个所选验证场景通过。
