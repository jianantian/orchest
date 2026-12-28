# 长会话补读验收

只需本目录、Rust stable、Python 3.9+ 和本地 SQLite 可用的文件系统。脚本在 Linux 或 macOS 上用 wait4 收集子进程资源。首次构建需要访问 crates.io 或已有缓存。全程使用公开 Rust SDK 0.8.0，合成数据，无需模型、产品或业务数据库。

从 Orchest 根目录运行，或先复制本目录到仓库外再从该目录执行 measure.py。选择新的输出目录。第二轮可以复用第一轮的依赖锁。

~~~sh
work=$(mktemp -d)
python3 examples/sdk-maturity/readback/measure.py "$work/first"
python3 examples/sdk-maturity/readback/measure.py "$work/repeat" --lock "$work/first/Cargo.lock"
~~~

每个输出目录保留源码、Cargo.lock、system.json 和逐阶段的 samples.jsonl。每组会话在新的临时目录创建，结束后清理。只通过脚本运行，最后一项会删除并重建临时库内的合成会话。避免同时运行其他大负载。脚本检查正确性，不设置机器相关的性能门槛。

## 怎么读结果

每轮有八个事件，依次为启动、工作开始、用户消息、工具调用、派发、工具结果、助手消息和终态。每轮作为一个事务追加。工具结果由指定数量的 ASCII 字符组成，最终回答只带轮次编号。所有读取都先假定宿主已授权，检查地址与已知的序号、工作归属、停止原因和回答。

| 阶段 | 操作和记录 |
|---|---|
| seed | 单写者建库，setup_us 包含造数、逻辑体积统计与写入，append_us 单列最后 20 次追加。随后用 Inspect 提取地址 |
| empty、last、all | 分别读取空尾页、最后一条和全量结果 |
| catchup、split | 追赶同一批十个终态，一次批读与十次相邻区间读取。后者按每组十次 SDK 调用耗时之和计量 |
| race | 每轮同时调度一个写入与两个独立连接的读取，连续 20 轮。fixed_us 固定原末条，follow_us 从上次确认位置读到当前可见末尾。post_commit_views 记录移动读者当轮已见新增事务的次数。最后追平并验证越界被拒 |
| restart | 新进程追加新回答，从故意落后一轮的已保存位置追赶，核对去重和同名重建 |

每个阶段换进程。单读者 first_us 记录首次调用或首组，文件可能已被系统缓存。随后 read_us 记录 20 个样本。延迟只计 SDK 调用，结果核验和再次编码不计入。并发组共用进程，调度和其他任务的开销可能影响墙钟时间。控制台以毫秒显示中位数和按排序取第 19 个样本的 p95，文件以微秒记录。

rss_bytes 为该进程整个阶段的峰值，含启动和检查。event_bytes 为写入事件逐条编码的 JSON 总字节数，page_bytes 为返回页的 JSON 字节数，db_bytes 为阶段结束后的主文件大小。inblock 和 oublock 为操作系统报告的块 I/O 计数。缓存和平台支持会影响计数，零值不能证明没有读取或写入。以上数据无法给出物理磁盘流量。

脚本覆盖正常进程交接和检查点落后。硬退出、审批和绑定一致性由[独立验收](../README.md)另测。实验结论见[迭代记录](../../../docs/iteration/sdk-maturity/issues/007-long-session-readback/results.md)。
