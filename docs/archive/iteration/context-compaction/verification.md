# 上下文压缩验收记录

[阶段目标](prd.md) · [Rust 使用说明](../../../guide/quickstart.md)

## 正确性

以下检查在 macOS arm64、rustc 1.99.0 上使用受控 adapter。通过捕获实际发送的消息、核对事件和重放投影来判断结果。模型输出固定，不能据此判断真实摘要的语义质量。

| Issue | 代表测试 | 观测结果 |
| --- | --- | --- |
| #393 | keyed_instructions_replay_without_entering_summary_or_handoff | 按键更新、撤销后重放的活动视图一致，摘要与交接不携带私有指令 |
| #394 | inclusive_boundary_and_exhaustion、actual_request_only_and_unknown_limits | 1000 窗口扣除 200 输出和 100 工具后接受 700，拒绝 701。未知窗口跳过容量判断 |
| #395 | cut_keeps_parallel_results_and_pending_corrections_together、failed_compaction_never_applies_hook_replacement | 调用和结果在切点同侧，更正按原角色保留，失败不提交 Hook 改写 |
| #396 | optional_input_can_be_removed_without_summary、large_tool_result_bypasses_cooldown_and_stays_paired、preflight_reuses_validated_projection_on_retry、rejected_candidates_and_provider_errors_are_terminal | 可缩减时零摘要，紧急处置可越过冷却，普通重试沿用已提交的历史。明确超窗不会派发工具或自动重启 |
| #397 | sqlite_reopen_checks_committed_projection_and_recovery、compare_history_and_rebuild | SQLite flush 后重开投影与授权一致，下一次请求匹配恢复后的模型视图。两组对照的两次普通请求均保留用户更正 B 和 fetch 工具配对，临时资料没有进入持久投影 |

SQLite 测试在关闭和开启 session-evidence 时分别通过。恢复至 400 token 窗口时，成功路径依次调用摘要、普通请求、普通重试，只提交一次 Compacted。空摘要和取消路径各调用一次摘要，无普通请求。窗口降到 1 时本地拒绝，零调用。后三条路径重开后均无 Compacted。开启记录后，尝试序列与 adapter 捕获一致，能区分本地拒绝、摘要返回但未应用、取消和已应用。取消中的摘要尝试有对应的结束记录。

## 两轮对照

基线为合并设计后的 `45c2e8dc`，候选为完成 #397 的 `cda09450`。每组各预热一次，随后取 11 次。两版本顺序运行。下表为首轮 RunCompleted 耗时中位数及最小至最大值，单位为微秒。替身没有流式首字，计时含首轮完成前的压缩，不代表网络首字延迟。

| 夹具 | 基线 | 候选 | 摘要次数 | 模拟输入 / 输出 token | 首轮日志字节 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 历史与摘要 | 11908（11856–12256） | 16515（16386–16622） | 1 | 2008 / 5 | 9100 |
| 宿主按次重建 | 998（983–1047） | 594（589–617） | 0 | 250 / 2 | 1266 |

后面三列在两版本的各次测量中一致。输入按两轮及摘要请求的消息 JSON 用 cl100k 统计，输出按替身返回的文本统计。日志从空会话算起，取首轮内存事件数组的 JSON 大小。缓存读写、真实 usage、费用和 SQLite 文件增量均未知。

两组均使用窗口 4096、阈值 0.1、保留目标 3。历史组保存 800 次重复的 ` document` 和用户更正。重建组由宿主掌握完整的当前资料范围，每次只注入 B。应在同一行比较版本差异。两组输入规模不同，不能把组间差额当成通用节省率。仅当宿主能完整重建且仍有权限时才适合按次注入，用户原话仍需保留。

初测并行运行基线与 `4d5e8b8f`，历史组中位数分别为 13114 和 24437 微秒。候选改为从尾部按需计数，避免重复估算全量历史，字节上界可放下时跳过分词。顺序复测仍比基线慢约 4.6 毫秒，超出本次波动范围。长请求还需要对包装后的摘要独立检查容量，短请求则通常能跳过分词。没有为消除回退而绕过发送前检查。

## 复现

从 `cda09450` 的仓库根目录执行。基线只移入同一份公开 API 测试。

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
base=$(mktemp -d)
git archive 45c2e8dc | tar -x -C "$base"
cp crates/orchest/tests/context_compaction.rs "$base/crates/orchest/tests/"
for tree in "$base" "$PWD"; do
  (cd "$tree" && cargo test --locked -p orchest --features sqlite-session --test context_compaction -- --nocapture)
done
cargo test --locked -p orchest --lib --features sqlite-session
cargo test --locked -p orchest --lib --features sqlite-session,session-evidence
cargo clippy --locked -p orchest --all-targets --features sqlite-session,session-evidence -- -D warnings
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
bash scripts/lint-check.sh
```

每行 CC_SAMPLE 的布尔值表示是否重建，数组依次为摘要次数、模拟输入、模拟输出、首轮微秒数、日志字节数。

## 绑定与恢复

用仓库的 [verify-orchest](../../../../.agents/skills/verify-orchest/SKILL.md) 执行下列离线验证。安装后的 Python wheel 通过 51 项，跳过 1 项。安装后的 Node 包通过 40 项，跳过 1 项。TypeScript 类型检查、Session、跨进程 SQLite 重启与离线路由均通过。两个绑定都通过本地 HTTP 流验证了超窗停止原因映射到终态 kind。使用本机调试构建，未连接真实提供方，也未覆盖其他平台的发布包。

```sh
CONTROL="$PWD/.agents/skills/verify-orchest/scripts/control-orchest"
RUN=$(mktemp -d)
trap '"$CONTROL" cleanup --run "$RUN"' EXIT
"$CONTROL" launch --run "$RUN" --extended
"$CONTROL" doctor --run "$RUN"
for feature in session restart model-routing; do
  "$CONTROL" drive --run "$RUN" --feature "$feature"
done
```

## 合并前检查

工作区测试通过 1448 项，忽略 7 项。SQLite 单独启用时库测试通过 466 项，加 session-evidence 时通过 479 项。两种 Clippy 检查、格式检查和仓库 lint 均通过。lint 仍提示部分文件超过 500 行，包括 523 行的 preflight_tests.rs。
