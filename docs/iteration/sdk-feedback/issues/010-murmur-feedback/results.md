# #556 · 2026-12-30 Murmur 同机联验

[接入手册](../../../../../examples/sdk-maturity/feedback-murmur.md) · [宿主测试](https://github.com/jianantian/murmur/blob/a72b4fc40b00b4403c03ddccd888ac6a62d61550/server/src/tests.rs) · [发布器](https://github.com/jianantian/murmur/blob/a72b4fc40b00b4403c03ddccd888ac6a62d61550/server/src/orchest_metrics.rs)

## 联验方式

以 Orchest 03ee497 为基线。用 git archive 取得 Murmur a72b4fc 的 server，按 Cargo.lock 解析 crates.io Orchest 0.10.0。临时 PostgreSQL 只监听本地私有套接字。模型响应由宿主测试的回环 HTTP 服务提供。未启用真实使用采集。

在临时副本的 spine_metrics_separate_tasks_skips_partial_rejected_and_real_sdk_stages 中，给 real_srv 的 metrics 启动现有 start_publisher。分别在首个请求前、首次梳理后、重复梳理后和空闲时等待 5.25 秒，检查实际发布文件，最后 close。未修改产品仓库、发布器、计数逻辑和 SDK。使用 test、synthetic、5 秒周期，授权读取 100 秒，宿主发布上限 120 秒，队列 12 窗，历史 24 窗。send 和 receive --daily 独立运行，每秒轮询。复跑单测可在 Orchest 仓库根目录执行以下命令。

```sh
python3 -B -S -m unittest discover -s examples/sdk-maturity -p 'test_feedback*.py'
```

## 第二轮采样

| UTC 时间 | 源文件累计请求 / 跳过 / 完整保存 / 组织器运行 | 计入日报的变化 |
|---|---|---|
| 05:41:26 | 0 / 0 / 0 / 0 | 首样只建基线 |
| 05:41:31 | 1 / 0 / 1 / 3 | 1 次请求，完整校验通过并保存 1 次，3 次运行 |
| 05:41:36 | 2 / 1 / 1 / 3 | 新增 1 次请求，因指纹未变跳过 |
| 05:41:41 | 2 / 1 / 1 / 3 | 空窗 |
| 05:41:42 | 2 / 1 / 1 / 3 | 退出补写，间隔 1 秒，单列 short |

两轮合成联验均得到 2 次请求、1 次跳过、1 次完整保存、3 次运行。第二轮授权起算 05:41:20，统计至 05:41:40。应收 4 个周期，首个没有前序采样点，覆盖 3/4，其中 1 个空窗。无队列淘汰、修订或冲突。撤销后两个进程退出，基线、历史与日报清除，报告仅余 disabled。原快照的停止和清理由宿主管理。

## 结论与边界

宿主沿用现有环境开关，不增加请求路径埋点、SDK 依赖或业务库访问。维护端需要专用目录、两项轮询任务、协同启停和保留期管理。宿主快照按秒标记进程启动时间，部署须保证单一发布者，无法辨别同时写入的多个实例。快照轮换、重启、预热和退出会丢失部分区间，观察覆盖率不能说明全部业务请求都已登记。没有首次判断、费用或真实用户收益证据。仍需另行授权后验证长期自然流量。
