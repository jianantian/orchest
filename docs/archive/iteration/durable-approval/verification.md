# 工具首次派发前的持久审批验收

[阶段 PRD](prd.md) · [Rust](../../../guide/quickstart.md) · [Python](../../../guide/sdk-python.md) · [Node](../../../guide/sdk-typescript.md)

## 可达路径与外部流水

[进程测试](../../../../crates/orchest/tests/approval_recovery.rs)为每个场景创建独立的文件 SQLite、参数目录和外部流水。父进程等到明确的就绪信号后强杀子进程并等待回收。工具每进入一次，校验 Hook 改写后的输入，再创建一个独立 UUID 文件写入并同步。流水不按调用 ID 去重。固定时钟取 10，截止值为 100。

| 强杀点 | 接管时的审批状态 | 接管前调用 | 恢复新增 | 最终调用 | 接管后的模型请求 |
|---|---|---:|---:|---:|---:|
| 等待已落盘，通知前，随后由 B 离线批准 | revalidate | 0 | 1 | 1 | 1 |
| 批准已落盘，派发标记前 | revalidate | 0 | 1 | 1 | 1 |
| 派发标记后，工具进入前 | unknown | 0 | 0 | 0 | 1 |
| 外部成功后，结果提交前 | unknown | 1 | 0 | 1 | 1 |
| 结果落盘后，步骤结束前 | settled | 1 | 0 | 1 | 1 |
| 首次执行报错，在 Caution 重试审批等待时 | unknown | 1 | 0 | 1 | 1 |

## 六组退出标准

1. **等待与接管**（#415–#419、#422）。hard_exit 的 A 在等待耐久后退出，独立进程 B 检查并答复后退出，父进程 C 用最新 observation 显式继续。B 无模型和工具，外部调用为零。原实例、请求和修订保持一致。[暂停测试](../../../../crates/orchest/tests/durable_approval.rs)验证通知时可查、普通恢复不改日志。
2. **派发屏障**（#419、#422）。上表第 2–5 行对应四个断点。仅凭标记无法判断外部是否成功，两个未知分支都不重派。已有结果保留原序号。继续后的模型请求已带原调用的结果。
3. **竞争与复核**（#416–#419、#422）。等待或决定持锁期间，另一进程检查成功但写入返回 Busy。[条件答复](../../../../crates/orchest/tests/approval_store.rs)验证同义、冲突、旧修订、到期和撤销。[复核矩阵](../../../../crates/orchest/tests/approval_dispatch.rs)覆盖旧观察、拒绝、取消、过期、域或版本变化、当前策略拒绝、预算、参数损坏和目录缺失。flush_failure 注入决定刷盘失败，检查未返回成功。派发标记刷盘报错当次均为零调用。重开时保留标记得到 unknown，丢失标记重新复核并调用一次，持久前缀落后得到 unconfirmed 并拒绝继续。丢失与滞后由测试后端模拟，SQLite 事务自身可能在 append 时已经耐久。
4. **兼容性**（#418–#420、#422）。重试等待被强杀后不复用首次授权。[旧日志测试](../../../../crates/orchest/src/session/log.rs)覆盖中断闭合。工作区原即时审批、工具内请求及取消用例继续运行。监督重启读取日志失败时不复用上次显式接管资格。
5. **混合工具组**（#420、#422）。[投影夹具](../../../../crates/orchest/src/session/approval/tests.rs)构造当前串行调度无法直接产生的 A/B/C/D 组合，答复前后各重放两次，截断补结果后重开，结果依次为原值、批准结果、TOOL_OUTCOME_UNKNOWN、TOOL_NOT_STARTED。可达的 B/D 组合由 group_before_correction 验证，一次调用、一次准备，模型看到完整配对后才读到更正，后续输入留给下一工作。
6. **三端一致性**（#421、#422）。cross_language 对同一 SQLite 比较等待、批准、结算的完整报告。Rust 创建等待，[安装的 wheel](../../../../crates/orchest/tests/fixtures/approval/decide.py)离线批准并在结算后重发同义决定，观察位置不变。[安装的 npm 包](../../../../crates/orchest/tests/fixtures/approval/continue.cjs)以当前配置重新注册工具，核对生效参数，只执行一次。报告不含生效参数哨兵、审计值、引用或摘要。

## 本地复现

macOS arm64，Rust 1.99.0、Python 3.14.5、Node 26.0.0。使用本地模型与回环服务，未调用外部模型或真实业务服务。验证进程退出，不推断断电、网络文件系统、分布式写权或外部服务的恰好一次保证。参数目录由宿主管理，原始事件日志和参数文件仅限受信访问。

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
bash scripts/lint-check.sh
cargo test --workspace
cargo test -p orchest --features sqlite-session --test approval_recovery -- --nocapture
cargo clippy -p orchest --features session-evidence --all-targets -- -D warnings
cargo test -p orchest --features session-evidence
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
(cd js && npm run build:types && npm run typecheck)
bash scripts/check-ts-event-wire-naming.sh
bash scripts/check-ts-event-variants.sh
```

按 [verify-orchest](../../../../.agents/skills/verify-orchest/SKILL.md) 执行扩展安装、doctor、restart、session、approval、discovery、python、model-routing。在清理前，用本次验证目录作为 RUN 执行额外的跨语言用例。

```sh
ORCHEST_TEST_PYTHON="$RUN/scratch/venv/bin/python" \
ORCHEST_TEST_NODE="$RUN/scratch/typescript/node_modules/orchest-sdk" \
cargo test -p orchest --features sqlite-session --test approval_recovery cross_language -- --ignored --nocapture
```

安装包测试 Python 52 通过、1 跳过，Node 41 通过、1 跳过。跨语言用例需要安装目录，在常规 cargo test 中忽略并单独运行。[PR #423](https://github.com/jianantian/orchest/pull/423) 在 1d0c57dd 上通过全部 10 项检查。[核心 CI](https://github.com/jianantian/orchest/actions/runs/50090237357) 与 [SDK 安装测试](https://github.com/jianantian/orchest/actions/runs/50090237405) 均通过。macOS 托管 runner 首次未分配，重试成功。Linux x64 覆盖 Python 3.11 / Node 18 和 Python 3.14 / Node 22，Linux arm64 与 macOS arm64 覆盖 Python 3.14 / Node 22。详见[四阶段联合复查](../../../review/session-recovery.md)。
