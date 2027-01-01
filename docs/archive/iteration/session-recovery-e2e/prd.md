# 会话恢复四阶段端到端回归

2026-12-18 · 已完成 · [PR #425](https://github.com/jianantian/orchest/pull/425) · [合并提交](https://github.com/jianantian/orchest/commit/c1e217901990c5012337d8f5a777ecd81b9bd2b5)

补齐[联合复查](../../../review/session-recovery.md)记录的测试缺口。以同一个 SQLite 实例完成两次真实压缩、中间的只读检查、离线更正和首次派发审批。以工具执行次数、模型收到的消息和持久事件为准，成功标准见[唯一实施项](issues/001-session-journey/spec.md)。不改变运行时契约，不验证真实摘要质量或断电恢复。

## 同一实例的验证路径

[实施项 #424](https://github.com/jianantian/orchest/issues/424) 复用[审批测试](../../../../crates/orchest/tests/approval_recovery.rs)原有的三端报告比对与脱敏检查。两种执行方式共享[开场与收尾断言](../../../../crates/orchest/tests/approval_recovery/journey.rs)。

1. Rust 子进程在 1024 token 窗口内发起请求。普通请求放不下完整历史，运行时调用摘要模型。实际工具请求应带第一份摘要和当前输入。准备 Hook 改写参数，首次审批等待落盘，进程退出，工具未调用。
2. 重开原文件并只读检查两次，对比日志、会话实例和观察位置。审批专用检查确认耐久位置。收到的更正指向原工作，按同一 ID 重发只接受一次。
3. [Python](../../../../crates/orchest/tests/fixtures/approval/decide.py) 离线提交更正并批准。旧观察位置接管失败。[Node](../../../../crates/orchest/tests/fixtures/approval/continue.cjs) 重新检查并接管，工具只收到一次 Hook 生效后的参数。回环模型核对摘要、同 ID 的工具调用与结果、紧随其后的更正。
4. Rust 在下一轮再次触发窗口压缩，检查更正已进入摘要输入，普通请求含第二份摘要和完整新输入。重建日志后原提交和审批仍已结算，重发及过期接管不追加事件。

过滤出持久边界后，顺序必须精确匹配 `compact → wait → accept → approve → dispatch → result → include → compact`。重复派发、提前纳入或少压缩一次都会使测试失败。

## 复现

本地 Rust 流程使用相同的文件 SQLite，离线答复和接管同样由 Rust 驱动。常规工作区测试覆盖它。单独运行时显式启用 SQLite 特性。

```sh
cargo test --locked -p orchest --features sqlite-session \
  --test approval_recovery journey::four_stages -- --exact
```

跨语言用例使用[隔离安装目录](../../../../.agents/skills/verify-orchest/SKILL.md)，需在清理前执行。也可将两个环境变量分别指向安装了 wheel 的解释器和已安装的 npm 包绝对路径。

```sh
export ORCHEST_TEST_PYTHON="$RUN/scratch/venv/bin/python"
export ORCHEST_TEST_NODE="$RUN/scratch/typescript/node_modules/orchest-sdk"
cargo test --locked -p orchest --features sqlite-session \
  --test approval_recovery cross_language -- --ignored --exact
```

[SDK 工作流](../../../../.github/workflows/sdk.yml)在 Linux x64、Python 3.14、Node 22 任务里复用安装后的发行包执行第二条命令。模型请求仅使用确定性适配器和本机回环服务。测试覆盖事件顺序与输入内容，不评价真实模型的摘要质量。

## 本地验收

2026-12-18 在 macOS arm64、Rust 1.99.0、Python 3.14.5、Node 26.0.0 上通过两条路径。每次新建独立数据库，每个流程内保持同一实例。两次摘要各对应一次普通请求，中间的接管触发一次工具调用和一次回环模型请求。更正接收、纳入各一次。第二次压缩后重试原提交和批准，日志未增长。

WORKFLOW.md 的格式检查、Clippy、仓库 lint、工作区测试均通过。verify-orchest 隔离安装的 Python 包 52 项通过、1 项跳过，Node 包 41 项通过、1 项跳过。跨语言用例在安装完成后单独执行通过。

## 远端验收

提交 `da6619c1` 的 10 项检查全部通过。[核心 CI](https://github.com/jianantian/orchest/actions/runs/50098568210) 覆盖构建、测试、lint 和最低 Rust 版本。[SDK 矩阵](https://github.com/jianantian/orchest/actions/runs/50098568258) 覆盖 Linux x64、Linux arm64 和 macOS arm64。[Linux x64、Python 3.14、Node 22 的任务日志](https://github.com/jianantian/orchest/actions/runs/50098568258/job/154470608679) 确认 `cross_language` 实际运行并通过。
