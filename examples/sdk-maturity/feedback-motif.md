# Motif 创作请求的同机回流

适用于 [Motif 6581bb9](https://github.com/jianantian/motif/blob/6581bb992c6ad7363a31377a0440e53030d37dc2/docs/orchest-feedback.md) 和 Orchest 0.10.0。使用同一份仓库提交的维护工具，无需新增埋点或更新依赖。[联验记录](../../docs/iteration/sdk-feedback/issues/011-motif-feedback/results.md)使用隔离进程和合成请求。

## 授权和启动

按[同机手册](feedback-relay.md)确定允许的实例、范围、样本、接收方和保留时间。一个专用进程对应一个全新目录。Motif 同时写 guided 和 studio，不能从聚合值中排除指定用户或项目。无法隔离授权范围、不能独立停用发布或需要抑制小样本时，先不要启用。

在 Orchest 根目录执行以下演练，限时 10 分钟。选择同一系统用户可读写的私有本地文件系统。宿主版本和策略由操作者核对。每份快照可核对 SDK、环境和样本来源。

```sh
umask 077
kit="$PWD/examples/sdk-maturity"
scope="$(mktemp -d)/creation"
relay() { python3 -B -S "$kit/feedback_relay.py" "$@"; }
relay init "$scope" --product motif --basis observations --environment test \
  --samples synthetic --sdk 0.10.0 --host 0.1.0 --policy 1 \
  --period 60 --slots 10 --history 10 --until "$(($(date +%s) + 600))"
relay send "$scope" --poll 2 &
sender=$!
relay receive "$scope" --daily --poll 3 &
reader=$!
```

在授权创建后启动新的隔离 Motif 实例。将以下环境仅传给测试服务，在服务管理器中另设本地发布期限。沿用产品的测试库和模拟模型配置。无需将库凭据交给维护工具。

```sh
export MOTIF_FEEDBACK_DIR="$scope/source"
export MOTIF_FEEDBACK_ENV=local
export MOTIF_FEEDBACK_SOURCE=synthetic
```

- 对应文件为 `motif-0.10.0-local-synthetic.json`。源文件由宿主每分钟原子替换，要求 0600。宿主 local 对应维护端 test，staging、production 同名。synthetic 两侧相同。仅对另行授权的真实流量使用宿主 real 和维护端 usage，并换独立目录。
- 第一次发布只建立基线。看到 warming 后再发起合成请求，等下一次发布后查看 `$scope/daily.md` 和 `$scope/report.json`。原文件只保存最新值，轮询须快于 60 秒。收到 stale 检查文件是否停更，invalid 检查权限、时钟、版本和字段。断档和重启重新建立基线，无法恢复被覆盖的快照。
- 窗口以 UTC 采样周期归档。history 以分钟计，若需保留最近两天，授权期和运行时间须足够，history 设 2880。将单实例和单次授权的覆盖率分开解读。

## 读数

每个入口独立报告。一次请求可以跨窗，含多个根运行。请求在开始时计数，阶段结果和费用在请求结束时归入观察。active 是当时的在途量，工具只用它计算已结束数。首稿解析通过率以已有明确解析判定为分母。原稿保留、完整新稿、局部编辑、对话、拒绝和失败分别计数。含降级的请求可能有可用结果，不重复计入总数。终态入队也可能是错误事件。

日报列出根运行结果和另计的 brief 调用。费用取已知请求的模型返回用量，按微美元累加。没有已知费用时显示未知。费用覆盖只按结束请求计算。重试或事件缺口可能导致费用未知。禁止用该值推算实际结算、用户采纳率或每项合格交付成本。缺报、空窗和没有已结束请求分别判断。

## 撤销与清理

先停止维护端读取，并按独立授权停止产品本地发布。Motif 不读取 enabled 标记，也没有内建的自动到期清理。宿主仍运行时，文件可能再次出现。生产者停机后删除专用文件，需要保留服务时按原配置移除三个开关并重启。

```sh
relay revoke "$scope"
wait "$sender" "$reader"
cat "$scope/report.json"
unset MOTIF_FEEDBACK_DIR MOTIF_FEEDBACK_ENV MOTIF_FEEDBACK_SOURCE
# 确认合成流量实例已经停止后执行
rm -f "$scope/source/motif-0.10.0-local-synthetic.json"
```

维护端撤销后报告只保留 disabled，基线、历史和日报一并清除。读取授权到期时由运行中的维护进程执行清理。进程提前停止时另行运行 revoke。
