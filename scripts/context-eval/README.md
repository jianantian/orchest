# Orchest 恢复请求的真实模型对照

固定 [#470 的合并提交](https://github.com/jianantian/orchest/commit/a2fa501ededd69f2f986ea466d7ba57df36baf2c)。测试源码位于 [context_paired.rs](../../crates/orchest/tests/context_paired.rs)。[Qwen2.5 1.5B](https://github.com/jianantian/orchest/actions/runs/51914048868) 和 [Qwen3 4B](https://github.com/jianantian/orchest/actions/runs/51914445777) 各使用四台 Linux CPU 运行机，每台各执行五对请求。评测分支与产品发布分开。

## 实验单位

一次实验从收到用户更正开始，到 Orchest 完成恢复或报告失败结束。先由固定脚本调用进程内只读工具，在 Session v2 中写入真实的工具派发及结果。随后将同一份前缀复制两次，用 AgentRun::resume_with_input 分别执行旧策略和显式开启的 ContextConfig。历史构造不计入耗时。模型接收的工具记录按固定文本模板写入 ChatML，最终轮只生成文本。历史摘要和最终回答均来自实际模型。这里不测试自主选择工具、写代码并执行测试或发送邀请的能力。

每类四个数据变体，每个变体均测试两个预算。宽窗口和紧窗口分别将 Orchest 的预检预算设置为 10,000 和 2,150，均包含 256 输出预留。底层服务窗口固定为 16,384。另取四个变体各运行一次无重复的负对照，两侧的请求摘要必须一致。重复读取组在同机交替调整顺序。无重复组固定先跑旧策略。每次完整请求关闭前缀缓存，服务预热请求单独运行。

| 任务 | 固定历史 | 严格成功条件 |
| --- | --- | --- |
| 代码回滚 | 对两个版本的 Rust 常量表各读三次。变化目标常量、所在行和新旧数值 | 输出可解析的 JSON，版本数值正确，替换行与原行完全相同 |
| 会议协调 | 读取五次周历，最后一次单独读取周二覆盖记录。变化目标时间和会议室 | 正确选择周四最早时段及会议室，明确不发送邀请，JSON 字段完全匹配 |

每个任务的两份不同材料均登记哈希并要求保留。普通策略走原有摘要逻辑，阈值 1.0，近期消息数 8。开启后只使用可验证的重复结果复用，不注入额外日程事实。两侧数据内容、工具表、模型、输出上限、采样配置相同。以严格匹配作为主指标，单独统计去掉 Markdown 围栏后的表现，不能用宽松口径改写主结论。

## 复现

在空闲 Linux 测试机上准备 Rust、Docker、curl、jq 和 Python 3.11+。脚本下载公开权重并校验 SHA-256，按镜像摘要拉取 llama.cpp。无需 API 密钥。仅在端口 8080 和容器名 qwen 均空闲时执行。

```bash
set -euo pipefail
cargo test --locked -p orchest --test context_paired validate_pairs -- --ignored --exact
export BENCH_MODEL=qwen25-1b5  # 第二轮改成 qwen3-4b
export RUNNER_TEMP="$(mktemp -d)"
bash scripts/context-eval/start.sh
for i in 0 1 2 3; do
  SHARD="$i" cargo test --locked -p orchest --test context_paired measure_pairs -- --ignored --exact --nocapture |
    sed -n 's/^.*PAIR_RESULT //p' > "$RUNNER_TEMP/$i.jsonl"
done
cat "$RUNNER_TEMP"/[0-3].jsonl > "$RUNNER_TEMP/results.jsonl"
python3 scripts/context-eval/summarize.py "$RUNNER_TEMP"
docker rm -f qwen
```

## 指标

- 任务成功要求运行完成且结构化答案完全匹配。运行失败和无法解析均计失败。
- 上下文成本用服务返回的实际输入 token 表示，包含同次恢复中所有摘要与普通请求。另报输出及总 token。没有采用厂商定价，不能按节省比例推算云端账单。
- 端到端延迟覆盖会话恢复、规划、预检、摘要及生成。对每一对计算 1 − 新耗时 / 旧耗时，再取中位数。服务端 prefill 和 decode 计时用于解释差异。没有测流式首字延迟。
- 统计程序拒绝缺对、重复样本、模拟输出、缓存命中和无效 token 数据。相同变体在不同窗口重复使用，不能把所有观测当作独立业务任务。

## 输出校验

`results.jsonl` 逐条保存回答、摘要、调用次数、两种 token 计数、逐请求耗时和消息哈希。`run.json` 记录实际提交、每台运行机 CPU、推理镜像及权重校验。`trials.csv` 供逐行查看，`summary.json` 为分组统计。可直接重算，不会再次调用模型。

```bash
for model in qwen25-1b5 qwen3-4b; do
  python3 scripts/context-eval/summarize.py "docs/review/evidence/context-live-470/$model"
done
```

`answered` 表示恢复流程生成了最终回答且正常结束。`pass` 表示严格任务成功。`facts_ok` 是诊断项，剥离代码围栏后只核对两个版本的数值，或日程的星期、时间和会议室。它允许定位事实正确但行动错误的情况。所有统计都保留失败，另列 `both_answered` 作为敏感性分析。对照数据均为合成内容。

## 输出上限诊断

[补测](https://github.com/jianantian/orchest/actions/runs/51915396023)只针对 Qwen3 4B 第一组两道紧窗口题。两侧分别将上限从 256 调到 512，窗口从 2,150 改成 2,406，保持扣除输出后的预算为 1,894，工具表相同。每侧重新执行。复现时设置 `BENCH_MODEL=qwen3-4b` 和 `CAP_PROBE=1`，只跑 SHARD 0 和 1。把 4 行原始结果放在独立目录，使用 `python3 scripts/context-eval/summarize.py --cap-probe 目录` 重算。此项为观察到摘要截断后的诊断，不合并进主样本。
