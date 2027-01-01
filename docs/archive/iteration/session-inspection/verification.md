# 会话检查与条件恢复验收

[阶段 PRD](prd.md) · [Rust 入口](../../../guide/quickstart.md) · [Python](../../../guide/sdk-python.md) · [Node](../../../guide/sdk-typescript.md)

## 如何判断读到了什么

检查从 Session v2 已可读的前缀重建执行事实。收到实时审批事件时，RequestOpened 可能仍在下一个检查点之前。安装包测试先读开放步，完成后再读请求打开与解决的序号。两次读取之间有写入时，观察位置会更新。只靠历史请求无法向运行中的 worker 答复。

新建 SQLite 会话在写入元数据的同一事务中分配实例标识，单独保存在 session_instances。原始 meta_json 与公开 SessionMeta 保持一致。旧库只读打开不建表，不补发标识。内存和 SQLite 读者都保留未知耐久位置。宿主实现可以返回有证据的较短耐久前缀。

## 回归证据

| Issue | 复核入口 | 结果 |
|---|---|---|
| #399 | execution_facts_are_scoped_and_redacted、rejects_incomplete_or_foreign_prefixes | 同一 run_id 重新启动后终态为空。工具未见派发、已派发和已结算三种状态分开。历史请求和压缩可读，原始错误与参数标记未泄露 |
| #400 | interrupted_cost_never_becomes_free_or_double_counted | 累计 10、25 取 25。相同尝试只列一次，冲突保留未知。中断后重用步号仍需核对早先的消费 |
| #401 | durable_prefix_is_independent、sqlite_identity_and_read_only_errors、inspection_coexists_with_exclusive_writer | 可读 9 且确认耐久 6 时分别报告，错误上界被拒绝。静态数据库字节不变，缺文件不创建。子进程占锁时读者成功，第二个写者被拒绝，退出后可重新取得写权 |
| #402 | fingerprints_compare_only_known_fields_at_active_boundary、两个 SDK 的 async run 测试 | A 切 B 显示授权域变化。无版本不推断一致，新启动缺描述不借用旧值。指纹不含测试用的原始路径 |
| #403 | check_condition_before_accepting_new_input、recovery_uses_grant_only_in_its_original_scope、same_name_and_length_cannot_reuse_a_sqlite_observation | 旧条件、占锁、复制库和同序号重建可区分。过期输入没有追加或调用模型。同域可复用许可，切域、再次恢复和切回均重新询问 |
| #404 | sdk_legacy_prefix、test_read_only_inspection、Node legacy SQLite 测试 | 三端运行同一份 [SQL 夹具](../../../../crates/orchest/tests/fixtures/sdk-runtime-events.json)。旧库无接管条件，终态定位在第 4 条。用量 9007199254740993 在 Node 保留为十进制字符串。无会话、空日志、断号及版本错误分类一致 |

验证采用 macOS arm64、Rust 1.99.0 和调试构建。使用本地模型替身与回环服务器。独立进程退出再重开 SQLite 后，run_id 一致，累计 token 从 15 增到 30，原有事件是新日志的完整前缀。未进行真实厂商计费验证。中断用量以截断的事件前缀验证，不能由此判断外部请求实际扣费。

在 static_handoff_switches_agent_and_completes 中，交接前后的模型调用都尝试取得第二把写锁，均被拒绝。运行退出后可以重新取得。监督器和 worker 共享本次运行的写锁，避免更换代理配置时释放写权。

本次跨进程测试在保存后有 8 条事件，继续执行后有 15 条。按键排序、无空格的 JSON 事件数组取 SHA-256，前 16 个十六进制字符分别为 `9182c21a32c2ee2c` 和 `267d02ae0517923f`。后者前 8 条与保存时逐条相等。重新测试会生成不同的时间和标识，应在同一次运行内比较。

## 复现

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
cargo test --locked -p orchest --lib
cargo test --locked -p orchest --features sqlite-session
cargo test --locked -p orchest --features sqlite-session,session-evidence
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
bash scripts/lint-check.sh
npm run typecheck
```

按 [verify-orchest](../../../../.agents/skills/verify-orchest/SKILL.md) 准备依赖。以下命令在仓库外安装两套包，保留验证结果并清理临时环境。

```sh
set -e
CONTROL="$PWD/.agents/skills/verify-orchest/scripts/control-orchest"
RUN=$(mktemp -d)
trap '"$CONTROL" cleanup --run "$RUN"' EXIT
"$CONTROL" launch --run "$RUN" --extended
"$CONTROL" doctor --run "$RUN"
for feature in session restart model-routing; do
  "$CONTROL" drive --run "$RUN" --feature "$feature"
done
```

## 本机结果

默认库测试 464 项通过。单独启用 sqlite-session 的 crate 测试通过 539 项，同时启用 session-evidence 通过 552 项。工作区通过 1460 项，忽略 7 项。Clippy、格式、仓库 lint 与 TypeScript 类型检查通过。lint 仍报告超长文件提示。安装后的 Python 测试 52 项通过、1 项跳过，Node 41 项通过、1 项跳过。Session、独立进程重开、离线路由均通过。

## 耗时对照

使用[计时夹具](timing.rs)在独立临时 SQLite 文件中预写一条 RunStarted 和指定数量的短 UserMessage。每组首次预热，后续 11 次分别使用新会话键。两版本的普通恢复均从调用 resume 计到 run.wait 结束，不含预写，也不先检查。另一次运行单独测量打开只读连接至取得报告的耗时。单位为微秒，给出中位数和最小至最大值。

| 消息数 | 基线普通恢复 | 候选普通恢复 | 候选只读检查 |
|---|---:|---:|---:|
| 10 | 1188（991–1518） | 1240（1162–1863） | 259（228–344） |
| 1000 | 6259（5528–10917） | 5679（5134–6327） | 3810（3393–5090） |

将写锁持有范围延长至整个受监督运行前，短日志恢复中位数增加 159 微秒。上表为调整后重测，短日志恢复中位数增加 52 微秒，两个中位数均在各自基线样本范围内。新增的单写锁与执行描述有每次启动的固定开销，本次没有分别归因。检查读取完整前缀，长日志成本随记录量增长。测试使用本地替身，不推断网络延迟或生产环境吞吐。

从包含归档的仓库根目录执行以下脚本。候选版本固定为 PR #405 的 d700fa6f。基线没有检查入口，两个普通恢复样本都去掉检查段。等待编译与其他并发任务结束再测量。

```sh
set -e
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
bench=$(mktemp -d)
fixture=docs/archive/iteration/session-inspection/timing.rs
for revision in 5b676f45 d700fa6f; do
  mkdir "$bench/$revision"
  git archive "$revision" | tar -x -C "$bench/$revision"
  sed '/begin inspection/,/end inspection/d' "$fixture" > "$bench/$revision/crates/orchest/tests/inspection_timing.rs"
done
cp "$fixture" "$bench/d700fa6f/crates/orchest/tests/read_timing.rs"
for revision in 5b676f45 d700fa6f; do
  (cd "$bench/$revision" && cargo test --locked -p orchest --features sqlite-session --test inspection_timing -- --nocapture)
done
(cd "$bench/d700fa6f" && cargo test --locked -p orchest --features sqlite-session --test read_timing -- --nocapture)
```
