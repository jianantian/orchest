# 给宿主接入本地运行反馈

适用于 SDK 0.8.0、0.9.0、0.10.0 和 [0.11.0](../releases/0.11.0.md)。示例按 0.11.0 编写，使用其他版本时将依赖和两端的版本标记一同改为实际版本。**只安装 SDK 不会采集或上传反馈。** 采集器和读取器随仓库示例提供，独立于 crates.io、PyPI 和 npm 的安装包。由宿主决定授权、范围、保留时间和接收方。

使用产品已有累计快照时，参见 [Motif 创作反馈](../../examples/sdk-maturity/feedback-motif.md)和 [Murmur 主线梳理](../../examples/sdk-maturity/feedback-murmur.md)。

需要断点恢复和按窗口重算时，参见[同机自动回流手册](../../examples/sdk-maturity/feedback-relay.md)。这组工具在 0.9.0 发布后加入仓库，需从同一提交取得整套示例。它使用独立的授权目录，不能与下文演练共用目录。

## 先选一种来源

| 宿主已有事实 | 接入方式 | 能回答的问题 |
|---|---|---|
| 请求、运行、原始输入、回复已经持久化 | 优先用下文的回执模式。各语言可复用本机读取器，查询由宿主提供 | 哪些请求没登记、没送达、没收到应有的回复 |
| Rust 宿主能观察主事件流和根结果 | 先接进程快照，再按需与宿主登记核对 | 哪些运行重试、压缩、截断或发生事件缺口，宿主是否误接纳 |
| 只有单次调用或业务校验 | 在原有调用处统计最终结果与校验，沿用宿主指标出口 | 校验通过、拒绝与未判定各有多少 |

同一次运行可能出现在多个来源里，分别核对，不能相加。Python 和 Node 可以使用宿主回执模式。下面的 Rust 观察模块没有对应的 Python 或 Node 包内接口。

## 五分钟内验证本机接收

从 [v0.11.0 源码](https://github.com/jianantian/orchest/tree/v0.11.0/examples/sdk-maturity)取得三个脚本，部署时固定同一个提交。旧的 0.8.0 发布标签不含这些示例。0.8.0 宿主若直接复制新版 Rust 模块并编译模块内的测试，需去掉 ModelRetry 测试构造中的 diagnostic 字段。以下命令在仓库根目录运行，只需 POSIX 本机文件系统与 Python 3.10+，无需产品库、模型、密钥或第三方 Python 包。

```sh
kit=$(mktemp -d)
cp examples/sdk-maturity/feedback_demo.py examples/sdk-maturity/feedback_pull.py \
   examples/sdk-maturity/feedback_report.py "$kit/"
python3 -B -S "$kit/feedback_demo.py"
```

演示使用合成回执和模拟时钟。先看到 `missing`，接着是 `complete registration_gap`。窗口已齐，三个请求只登记了两个。下一窗口缺报显示 `stale`。补齐后重复读两次，仍为 `registered 3/3, replied 2, failed 1`。最后撤回授权，报告只剩 `disabled`。演示自行清理临时数据，保留上面的脚本目录供后续使用。

要验证正式包的运行观察，另运行 [独立消费者检查](../../examples/sdk-maturity/README.md)。`bash examples/sdk-maturity/check.sh` 在临时项目安装公开包，使用回环模型。查看 `Synthetic SDK feedback`，再对照本机回执演练。两次检查分别覆盖运行观察和本机交接，均不能证明线上覆盖率。

## 路径一 · 已有持久化回执

每个实例、项目范围、入口、制品版本和环境单独建一对目录。先用合成数据验证。示例每五分钟一窗，保留十二窗，授权一小时。保留同一 shell 中的变量。

```sh
inbox=$(mktemp -d)
reports=$(mktemp -d)
touch "$inbox/enabled"
expires=$(($(date +%s) + 3600))
python3 -B "$kit/feedback_pull.py" "$inbox" "$reports" --basis receipts \
  --sdk 0.11.0 --samples synthetic --period 300 --slots 12 \
  --until "$expires" --poll 15 --prune &
reader=$!
```

这条命令只启动接收端。**宿主还要启动一个生产者**，复用现有定时任务或独立脚本。给它相同的交接目录、版本、样本类型、周期、保留窗数与到期时间。不要把数据库凭据交给接收器。

1. 仅在授权有效且 `enabled` 为空普通文件时读取。按该文件状态变更后的第一个完整 UTC 窗口开始，跳过启用时的部分窗口。接收器最多接受七天授权和 360 窗。
2. 在请求路径外做有超时的只读查询。以持久化的原始请求为分母，按原请求时间分窗。在同一账户和项目内关联运行、原始输入和对应回复。先在本机按身份去重。该格式适用于每个请求对应一个根运行的入口，多次尝试需先在宿主定义归属。
3. 在同一快照内重查保留范围内所有已结束的窗口，包含零请求窗口。在途运行和迟到回复更新原窗口。查询失败或授权范围不存在时停止本轮发布，不能写零。
4. 输出 [固定字段和时间规则](../../examples/sdk-maturity/README.md#持久化的宿主回执)。可参考 [演示中的文件结构](../../examples/sdk-maturity/feedback_demo.py)。发布前再次核对授权，在同一私有目录用 0600 临时文件原子替换 `receipts.json`。版本按实际部署制品填写。切换环境、授权或版本时使用新目录。
5. 在维护任务中读取 `$reports/report.json`。检查文件时间、`status`、`through`、`totals` 和 `review`。轮询结果覆盖上次值。停机后旧报告不会自行更新。只要缺失、过期、不可用或无效，就不能将本次观察算作零使用。

运行中的宿主应保持读取和写入间隔明显短于窗口。切窗后可能短暂出现 `stale`。首窗前的 `warming` 属正常状态。仅在获准收集实际使用数据时，双方同时改用 `--samples usage`。

## 路径二 · Rust 根运行

将 [feedback.rs](../../examples/sdk-maturity/feedback.rs) 作为宿主模块引入。依赖 `orchest = "=0.11.0"`、`serde_json = "1"`、`tempfile = "3"`。按 [delivery.rs](../../examples/sdk-maturity/delivery.rs) 的现有流循环接入。宿主初始化一次 `Feedback::new([0, 11, 0], true)`，每次根运行调用一次 `begin()`，在主流中借用事件调用 `observe(&event)`，排空后读根结果并调用 `finish(outcome.as_ref().ok(), verdict)`。业务校验尚未执行时传 `None`。不要给重试或补读再计一次启动。

- 已有指标出口时，可定期读取 `snapshot()`。使用文件时由宿主选择独立私有路径，以 `publish` 启动，停机时调用 `close()`。执行 `python3 -B "$kit/feedback_report.py" "$SNAPSHOT" --max-age-seconds 180` 检查快照。每个进程分开，不能累计相邻快照。
- 需要独立覆盖分母时，额外引入 [feedback_window.rs](../../examples/sdk-maturity/feedback_window.rs)，按[宿主登记与封窗示例](../../examples/sdk-maturity/README.md#宿主覆盖率与本地回流)在本地关联。选择 `--basis sdk`，使用专用目录。这个模式只接收已封存窗口，停止时间由宿主控制。不要给没有模型调用凭据的入口虚构覆盖率。

## 让数据进入维护流程

| 信号 | 先核对什么 | 如何验证改进 |
|---|---|---|
| 长时间缺报、`invalid` 或 `unavailable` | 权限、进程、时钟、查询失败、制品与样本类型 | 暂停采集再恢复，确认缺报可见、保留期内能补齐 |
| `registration_gap`、`input_gap`、`reply_mismatch` | 在途、宿主写入顺序和关联范围。只在宿主内查具体记录 | 待在途结束后重查同一窗口，核对独立请求数，避免重放业务 |
| `accepted_truncation` 或 `incomplete_observation` | 主流是否读全、根结果与业务判定是否一致 | 用合成截断或中断样本复现，修复后重复运行，比较同范围结果 |

宿主负责查看本地异常并决定是否分享。确认可复现后，向维护者提供版本、制品来源、脱敏复现和预期差异。修复后用同口径复测，再看后续授权窗口。示例不自动上报、创建工单或读取其他宿主。费用依赖发送与结算凭据，业务质量依赖独立验收。两者都不能由回复数推断。

## 停止与隐私

回执模式下撤回授权，并保持接收器运行到它清空报告。以下命令仅适用于上面创建的专用目录。

```sh
rm -f "$inbox/enabled"
wait "$reader"
cat "$reports/report.json"
```

确认报告只含 `disabled`，宿主生产者也已退出。只给专用目录启用 `--prune`。若进程被强杀，按授权清理残留文件和访问权限。Rust 快照模式需单独关闭发布器并清理快照。

使用可信的同机操作员和私有目录。只交换固定计数与时间元数据。小样本仍会透露活动节奏，切勿自动公开报告。原始输入、输出、用户标识、错误、轨迹、凭据及数据库权限留在宿主。跨机传输需要另行设计授权和删除机制。
