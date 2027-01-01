# 同机反馈自动回流

[窗口格式](feedback-contract.md) · [宿主接入](../../docs/guide/feedback.md) · [galac 联验](../../docs/iteration/sdk-feedback/issues/007-local-relay/results.md)

这是一组随仓库分发的独立工具。安装 Orchest 0.9.0 不会启动它们。Python 3.10+ 标准库即可运行，需要支持文件锁、原子替换与 SQLite 的本机 POSIX 私有目录。产品只需把授权的聚合写入 source。发送与接收进程均无需产品库凭据，不访问网络。

## 先在本机演练

在 Orchest 根目录执行。第一条命令使用合成窗口和模拟时钟，自动测试迟到修订、断档、重启、错版、撤权与过期。后面的命令创建一个真实的短期本机授权，用 Murmur 合成样本示范交接。仅在新建的专用目录内执行。

```sh
python3 -B -S -m unittest discover -s examples/sdk-maturity -p 'test_feedback*.py'
umask 077
kit="$PWD/examples/sdk-maturity"
work=$(mktemp -d)
scope="$work/organize"
until=$(($(date +%s) + 120))
python3 -B "$kit/feedback_relay.py" init "$scope" --product murmur --basis tasks \
  --environment test --samples synthetic --sdk 0.9.0 --host 0.1.0 --policy 1 \
  --period 5 --slots 12 --history 24 --until "$until"
python3 -B "$kit/feedback_relay.py" receive "$scope" --daily --poll 1 &
reader=$!
python3 -B "$kit/feedback_relay.py" send "$scope" --poll 1 &
sender=$!
python3 -B - "$kit" "$scope" <<'PY'
from pathlib import Path
import json, sys, time
kit, scope = map(Path, sys.argv[1:])
g = json.loads((scope / 'grant.json').read_text())
item = json.loads((kit / 'feedback_samples.json').read_text())[-1]
item['profile'] = g['profile']
end = g['since'] + item['profile']['period']
item['window'].update(end=end, period=item['profile']['period'])
time.sleep(max(0, end - time.time()))
tmp = scope / 'source' / 'sample.tmp'
tmp.write_text(json.dumps(item))
tmp.replace(tmp.with_name(f'window-{end}.json'))
PY
sleep 3
cat "$scope/daily.md"
python3 -B "$kit/feedback_relay.py" revoke "$scope"
wait "$sender" "$reader"
test ! -e "$scope/daily.json" && test ! -e "$scope/daily.md"
cat "$scope/report.json"
```

示例第一个完整窗口有 2 个请求，跳过 1 个，1 个写冲突，合格保存为 0。没有写入后续空窗时会出现缺报。停用后报告只保留 disabled。

## 接入产品

1. 操作者先确认获准的产品、实例、项目范围、接收人、字段、保留时间和到期时间。每个互斥分区、入口、来源及版本组合使用全新目录。真实使用需明确授权，产品与工具同步选择 usage。默认用 synthetic 预演。部署版本和验收规则有变化时切换目录，不要改写既有登记。
2. 用 init 创建授权。host 与 sdk 按实际制品填写三段数字。policy 标记业务判定版本。environment 取 test、staging 或 production。时间均为 UTC 整秒，until 最多为 7 天后。跳过授权时的部分窗口，授权须长于首个完整窗口。slots 是发送端最多保留的近期窗口数（1–360），history 是接收端重算的窗口数（slots 至 4096）。两者均受授权期限制。
3. [Murmur](feedback-murmur.md) 与 [Motif](feedback-motif.md) 的本地发布器有独立授权与停用流程。其他来源只给产品生产者提供范围凭据。按下表写入 `$scope/source`。检查 enabled 为本次授权的空普通文件，过期或标记撤销后立即停写。在同目录写 0600 临时文件，发布前再次核对授权，再原子替换。绝不在请求路径等待采集完成。产品与操作员负责在输出前抑制敏感小样本，不用假零值代替。
4. 用同一可信系统用户分别运行 send 和 receive。每个角色每个目录一个实例。省略 poll 时只处理一轮，可接已有定时任务。持续轮询时建议间隔明显短于窗口，例如 300 秒窗口配 15 秒轮询。先启接收端可检出发送者完全停机。让外部监督进程独立检查进程退出和报告修改时间。
5. 维护端只读 report.json。对照独立业务分母执行下方检查，保存到授权范围外或传给 Agent 前需另行确认。停用时先停止宿主发布，运行 revoke 并确认三个进程退出，检查报告和残留文件。重新启用必须新建目录。

| 接入 | 产品生产者写入 | 约束 |
|---|---|---|
| galac / receipts | 复用项目服务的 coordinator_feedback.py，目的目录为 source，输出 receipts.json | 生产者与 init 的 period、slots、until、sdk、samples 相同。生产者持有只读 PostgreSQL 权限，接收端只看计数。回执按原请求窗重查，禁止回滚发布旧快照 |
| Motif / observations | 服务在 source 每分钟替换一个累计文件 | [按入口统计](feedback-motif.md)首次解析、回退、终态入队及已知模型费用。不可据此推断用户采用 |
| Motif / sdk | [Window::seal](feedback_window.rs) 输出 window-END.json | 主流排空后每窗仅封存一次。按业务请求另建 tasks 目录核对用户交付，阶段数不能算入请求数 |
| Murmur / observations | 服务在 source 原子替换 snapshot.json | [专用实例](feedback-murmur.md)按相邻采样点观察事件变化。发布与维护需分别授权和停用，不参与任务验收和版本对照 |
| Motif 或 Murmur / tasks | 将[样例](feedback_samples.json)中的单个 tasks 包写到 window-END.json | END 为窗口末尾的 UTC 秒数。保留独立请求分母。完整替换同窗时严格递增 revision，同一修订只能有一个值。跨进程持久保存修订号，状态丢失后先核对再恢复 |

## 日报和版本对照

给接收进程加 `--daily` 即可启用。无需新建进程、修改产品或提供其他凭据。每次成功接收会从已提交的窗口重算保留期内各日的数据。读取 `daily.md` 看摘要，读取 `daily.json` 复核分子和分母。两份文件分别原子替换，核对生成时间是否一致。滚动报告仍为 report.json。取消该选项后，下一次成功接收会移除两份日报。撤权或到期清理也会移除它们。升级时整套替换维护脚本，同时停止旧版本进程。

- 按窗口结束前一秒所属的 UTC 日期统计。午夜结束的窗归前一天。closed 表示该日已结束，之后仍可收到修订。partial_start 表示只覆盖授权后的部分日期。当天只算已结束窗口。只看 status 无法判断是否拥有完整一天。
- expected = valid + missing + conflicts + expired。idle 包含在 valid 内。expired 是该日授权内已过接收保留期的窗口。整日超出保留期后不再列出。使用 5 分钟窗口时，两天有 576 窗，history 设为 864 可多留一天。发送端 slots 仍限制可补交的时间跨度。
- late 统计接收端在下一窗结束时或更晚才首次持久化的有效窗口。revised 统计当前修订号大于 1 的有效窗口。两者可重叠。updated 为该日有效窗口最新一次写入的 UTC 秒数，重复提交不刷新它。旧记录的首次到达时间无法还原，计入 timing_unknown。来源状态和队列淘汰只反映授权整体。
- 先看覆盖，再读已收到样本的指标。JSON 比率用 [分子, 分母]，分母为零时为 null，没有有效窗口时 measures 为空。回执只核对登记与送达，SDK 重试数除以根运行数。任务剔除跳过，最终判定包括接受、拒绝和部分采纳，只有完整接受计入合格。首次与最终判定覆盖可不同。
- 已知费用按币种分别列出。只有同批需判定任务全部有最终判定和完整账单、币种一致且存在合格交付时，才给出每项合格交付成本。JSON 保留微单位总额和合格交付数，摘要换算成原币。存在缺报时不能外推全天。

对照两个仍在授权和保留期内的完整日期。先核对双方用途和阅读权限，再在私有终端执行，避免将输出送入公共日志。参数依次为基线目录、基线日期、目标目录、目标日期。可在同一目录对照两天。

```sh
python3 -B examples/sdk-maturity/feedback_relay.py compare "$baseline" "$before_date" "$scope" "$after_date"
```

日期使用 YYYY-MM-DD。命令在两端授权锁内从接收库重算，只向标准输出写入 JSON。未启用日报时也可对照已用本版接收过的窗口。不接受进行中的日期、授权不足一天或已被部分淘汰的日期。产品、入口、环境、合成或使用样本、来源、周期和验收规则必须一致。缺报、判定或费用覆盖不足、宿主和负载变化会提示核对。请复核模型、任务构成和部署范围，不能把走势直接归因于 SDK。未自动保存对照结果。另存副本须纳入原授权的删除流程。

[两日回放与 galac 实测](../../docs/iteration/sdk-feedback/issues/008-coverage-daily/results.md)

## 运行与排障

- 同机发送端对完整快照逐窗校验，在 queue.sqlite 保留近期窗口和待收标记。接收端从同一私有目录读取，按登记复核后提交到 history.sqlite，再确认队列。只重算各窗最新版本，不叠加相邻报告。目录锁仅协调维护进程。锁忙或数据库不可用时退出本轮，轮询模式退避并重试，不影响产品请求。
- 检查报告新鲜度、through、source、status、expected、valid、idle、missing、conflicts 和 review。有效空窗计入 valid 与 idle。未收到窗口时 totals 为空。完整窗口仍可能有登记或送达缺口。跨窗时先等待一次采集和转发，持续缺报再检查时钟、权限、生产者与目录。停机后的旧报告不会自行失效。
- 同号不同值隔离整窗，任务需要更高修订才能恢复。封存的 SDK 窗口冲突留待本机核对。dropped 是授权期内淘汰的未确认窗口数，确认丢失也可能使其增加。发生 queue_loss 时核对范围，不能只看总数。超出发送保留期的修订无法补回。无账单时 billing 为 null，已知分币种计数不能直接推算完整费用。
- 删除 enabled 或到期后，任一维护进程在下一轮清理本次授权的队列、历史和专用源文件。强杀、权限错误、磁盘故障或停机可阻止清理，应独立安排到期执行 revoke，手工核对后删除专用目录和授权范围内的副本。原产品数据库不受影响。禁止在此目录混放业务文件。
- 此设计假设同机可信操作者与单一目录所有者，不提供多租户隔离、跨机认证或公网传输。不要把 SQLite 文件放到共享网盘。每个目录独立重算，尚无跨产品集中日报。
