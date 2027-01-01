# 长会话补读验收

只需本目录、Rust stable、Python 3.9+ 和本地 SQLite 可用的文件系统。脚本在 Linux 或 macOS 上用 wait4 收集子进程资源。首次构建需要访问 crates.io 或已有缓存。默认使用公开 Rust SDK 0.8.0，合成数据，无需模型、产品或业务数据库。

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

## 区分快照、投影和释放

在 Orchest 根目录使用同一版本的消费者。直接传 `--profile` 使用已发布的包。额外指定 `--source` 才会从指定检出目录编译 orchest 与 orchest-protocol。此选项针对仍标为 0.8.0 的开发分支，输出目录独立于工作区。

~~~sh
work=$(mktemp -d)
probe=examples/sdk-maturity/readback/measure.py
python3 "$probe" "$work/public" --profile
python3 "$probe" "$work/candidate" --profile --source "$PWD" --lock "$work/public/Cargo.lock"
diff -u "$work/public/Cargo.lock" "$work/candidate/Cargo.lock" || true
~~~

检查锁文件差异。源码构建会移除两个本地包的注册表来源和校验和，其他差异应先排除再对比。重复实验使用同一份 public/Cargo.lock 和新输出目录，记录源码提交。去掉 `--profile` 可以用候选重跑原六组任务。

此模式只比较十万事件和 64 KiB 工具正文两组。snapshot 测量取得完整快照和释放它的时间。restore 在快照上额外构造并释放完整 SessionProjection。这两项供诊断，不能绕过 read_results 的身份和确认检查交付正文。first、last 和 all 使用正式查询入口分别读最早一条、最后一条和所有终态。以上各用一个进程，预热一次再取二十次。race 和 restart 继续验证并发读写及换进程接续。见[候选对照与限制](../../../docs/iteration/sdk-maturity/issues/008-readback-cost/results.md)。

## 后台补读与前台响应

用真实 AgentRun 和文件 SQLite，在受控模型等待时可靠提交后续请求和当前工作的更正，然后取消。新进程用上次检查得到的 observation 有条件地继续。模型适配器检查压缩标记、历史工具内容和输入次数。消费者核对回执、根结果、持久终态及结果位置，任何断言失败都会中止实验。

~~~sh
work=$(mktemp -d)
probe=examples/sdk-maturity/readback/measure.py
python3 "$probe" "$work/public" --foreground --repeats 6
python3 "$probe" "$work/candidate" --foreground --repeats 6 --source "$PWD" --lock "$work/public/Cargo.lock"
diff -u "$work/public/Cargo.lock" "$work/candidate/Cargo.lock" || true
~~~

每个 trial 在三个规模各跑三种策略，逐轮轮换先后顺序。每种策略使用新库，history、cancel 和 resume 各用独立进程。history 给每轮工具调用和回答补齐步骤边界，每轮 12 条事件。67 轮和 8,334 轮的工具正文为 128 B，667 轮为 16 KiB。首个运行前写入同一份合成 Compacted 记录，固定模型输入。本实验不衡量自动压缩质量。

- idle 只做前台操作。once 在提交后续请求和重启继续时各发起一次读取。poll 从相同时机开始，上一页返回后立即从 through 继续，直到前台操作结束。每个阶段使用独立连接，reads 包括结束时仍在途的最后一次读取。线程同时起跑，不保证具体的锁获取顺序。
- samples.jsonl 中 later_us 和 edit_us 分别量到两份持久接纳回执，cancel_us 从请求取消量到主流关闭并取得根结果。resume_us 从新进程调用 resume 量到取得根结果，含重建，不含进程启动和打开数据库。后台连接准备、等待后台退出和事后核对均不计入这些时间。rss_bytes 覆盖整个子进程。
- 后台读者只模拟负载。实际确认由前台检查结果归属后完成。取消后，原更正须已取消且未纳入，后续请求仍待处理。恢复后，原更正记录不变，后续请求只交给模型一次，检查点之后恰好一份完成结果，再次补读为空。这些检查不提供外部副作用恰好一次的保证。

见[完整任务对照](../../../docs/iteration/sdk-maturity/issues/009-foreground-controls/results.md)。
