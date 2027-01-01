# Murmur 主线梳理的同机回流

适用于 [Murmur 服务 a72b4fc](https://github.com/jianantian/murmur/blob/a72b4fc40b00b4403c03ddccd888ac6a62d61550/server/src/orchest_metrics.rs) 和正式 Orchest 0.10.0。[联验结果](../../docs/iteration/sdk-feedback/issues/010-murmur-feedback/results.md)使用合成请求。只需仓库里的 Python 标准库工具和服务已有的快照发布器。SDK 不会自行采集或联网。

## 在授权的隔离实例演练

先按[同机手册](feedback-relay.md)确认权限、保留期和样本范围。需要同时授权宿主本地发布与维护端读取，两者独立停止。一个新目录只给一个进程、一种用途，服务进程与维护工具用同一系统用户。快照包含整个实例的汇总，无法再按用户、项目或副本拆分。涉及敏感小样本或部分租户时，先隔离范围，做不到就不要启用。

在 Orchest 根目录执行。示范限时 10 分钟，使用 5 秒周期与 1 秒轮询。真实部署按实际制品登记 host、sdk、环境、样本类型和策略。host 与策略由操作者核对，快照无法证明这两项。授权前已有进程的历史计数不接收。

```sh
umask 077
kit="$PWD/examples/sdk-maturity"
scope="$(mktemp -d)/organize"
relay() { python3 -B -S "$kit/feedback_relay.py" "$@"; }
relay init "$scope" --product murmur --basis observations --environment test \
  --samples synthetic --sdk 0.10.0 --host 0.1.0 --policy 1 \
  --period 5 --slots 12 --history 120 --until "$(($(date +%s) + 600))"
relay send "$scope" --poll 1 &
sender=$!
relay receive "$scope" --daily --poll 1 &
reader=$!
```

在同一个 shell 用下列环境启动专用测试实例。按服务原有方式提供测试数据库和本机模型端点。不要将这些开关写进共享配置。Murmur 的时间戳精度为秒，须在授权建立的下一秒或更晚启动。服务启动时要读到这些变量。

```sh
sleep 1
export ORCHEST_METRICS_ENABLED=true ORCHEST_METRICS_LOG=false
export ORCHEST_METRICS_DIR="$scope/source"
export ORCHEST_METRICS_ENV=test ORCHEST_METRICS_SAMPLES=synthetic
export ORCHEST_METRICS_PERIOD_SECS=5 ORCHEST_METRICS_TTL_SECS=600
```

确认宿主发布的 snapshot.json 是 0600 普通文件，环境名、周期、样本类型、SDK 与登记逐项相同。默认 local 不等于 test。宿主本地发布到期时间须覆盖读取期限，并独立获得授权。首次看到 warming 后发起梳理，等待一个周期，再用相同来源重复请求。读取 `$scope/daily.md` 和 `$scope/report.json`。验证顺序与[自动化测试](test_feedback_murmur.py)一致。

## 如何读数

- 首份有效快照只建立基线。发送端在私有队列事务中同时更新基线和观察包。只持久化授权计数与时间。原文件包含的库运行、模型阶段与诊断不转发。复用接收队列去重，重复发送或重启维护进程都无需重新累加。
- review 和 adjust 分别核对再合计。组织器的运行、重试和事件缺口单列。保存数来自持久化与交付计数的交叉检查。请求、跳过、校验和保存可跨窗。计数无变化时记空窗，在途任务仍可能存在。首次合格率、费用和用户采用情况未知。
- [观察窗](feedback-contract.md#相邻采样的事件观察)按 UTC 采样周期归档。预热期间已过的周期也计入应收数。缺报保留未知。发布进程变更显示 restart，漏写、错过周期或采样漂移过大显示 gap，重新建立基线。退出时不足一周期的样本显示 short。文件达到一个周期未更新显示 stale。倒退、错版、权限异常和未知字段显示 invalid。无法补读被覆盖的原始快照。
- 文件只保留最新值。轮询应快于生产周期。保留上限为 history 个周期，示范为 10 分钟。长时间观察时按授权调整周期和保留量。版本或授权范围变化必须换目录。

## 停止

及时撤销维护授权，停止宿主发布并清理原文件。Murmur 不读取 relay 的 enabled 标记。仅撤销 relay 无法停止宿主本地写入。服务正常退出还可能写最后一次快照。需要保留服务时按宿主流程关闭开关并重启。确认发布进程已退出后再清理其文件。

```sh
relay revoke "$scope"
wait "$sender" "$reader"
cat "$scope/report.json"
unset ORCHEST_METRICS_ENABLED ORCHEST_METRICS_LOG ORCHEST_METRICS_DIR
unset ORCHEST_METRICS_ENV ORCHEST_METRICS_SAMPLES ORCHEST_METRICS_PERIOD_SECS ORCHEST_METRICS_TTL_SECS
# 确认专用实例停止发布后执行
rm -f "$scope/source/snapshot.json"
```

撤权、维护授权到期或发送端读到匹配的 disabled 后，维护进程清除基线、队列、历史和日报，报告只保留 disabled。两个进程都停止时需要手动执行 revoke。
