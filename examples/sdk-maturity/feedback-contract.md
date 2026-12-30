# 反馈单窗契约 v1

适用于独立维护任务。参见 [F3 计划](../../docs/iteration/sdk-feedback/feedback-loop.md)。用 Python 3.10+ 在本目录检查[五份合成窗口](feedback_samples.json)。

```sh
python3 -B -S feedback_contract.py feedback_samples.json
python3 -B -S -m unittest test_feedback_contract test_feedback_pull test_feedback_report
```

离线工具检查数组中每个包的结构与内部一致性，不做身份认证或累计。实际接收时另用私有注册信息校验。只处理可信宿主在本机产生的授权汇总，禁止将样例中的标签当成真实部署信息。

## 一个包对应一个来源的一个窗口

- `schema` 为 1。`profile` 的字段必须与登记完全相符。当前入口为 galac/coordinator、motif/creation、murmur/organize。环境取 test、staging 或 production。样本取 synthetic 或 usage。sdk 和 host 为三段数字版本，policy 是正整数验收规则版本。一个实例、授权范围和互斥分区各用独立私有目录。
- `period` 为 1 至 86400 秒。`window.end` 是 UTC 整秒，代表左闭右开区间 [end − period, end)。每次发送完整计数。`revision` 从 1 开始，重传不变，回执与业务验收可修订。SDK 只接受已封存的第 1 版。
- `basis=receipts` 取 [宿主回执](README.md#持久化的宿主回执)的 windows 单行。每个登记对应一个运行状态。登记数不能超过独立请求数。送达和回复分别不超过登记。3 条请求的两次修订应保留最新的 3 条，不加成 6 条。
- `basis=sdk` 取 [Window::seal](feedback_window.rs) 的单个文件。观察数与独立登记数可以不同，差值保留核对。累计 snapshot、在途窗口及多余字段均拒收。接纳截断的交叉计数单独保留。
- `basis=tasks` 由产品按原任务创建时间关联并去重。window 带 schema、end、period、sdk、synthetic、counts、billing。counts 中 tasks 减 skipped 等于 accepted、rejected、partial、unassessed、pending 之和。首次合格 first_pass 不超过 first_assessed，后者不超过需判定任务数。kept_input、validated、write_conflicts 是旁证，不能再加进总数。写冲突指已通过校验但最终因冲突未保存的任务。

Motif 按独立请求表核对 1 个创作任务和 3 个运行。保留原稿且用户未判定时标 unassessed。Murmur 跳过 1 次、校验后写冲突 1 次，合格保存为 0。产品需在本地测试分母，聚合后无法从运行数还原用户任务。无判定时首次判定覆盖为零，合格率未知。

费用未知时 billing 为 null。有对账凭据时填写 currency（USD 或 CNY）、covered（已完整结算的需判定任务数）、micros（这些任务的全部尝试费用，百万分之一货币单位）。费用覆盖不足、业务未结或没有合格交付时不计算单位成本。不同币种分别核算。这里没有用户、项目、请求或模型名称字段。

## 相邻采样的事件观察

`basis=observations` 支持 [Murmur](feedback-murmur.md) 和 [Motif](feedback-motif.md) 的同机适配。单独登记，接收端只收第 1 版。窗口只有 end、previous、observed 和固定字段的 counts。两个实际 UTC 采样点分别位于 [end − period, end) 和 [end, end + period)，间隔为 period 或 period + 1 秒。end 是采样周期的归档边界。计数取实际两点间的变化，跨午夜仍按 end 所属窗口归档，不能还原请求发生的确切时段。

宿主原文件仅作为本地输入。每个采样周期最多一份观察包。接收端按 end 去重，重新读取不追加。请求启动、校验和保存可分处不同窗，日报分别计数，不推导验收、费用或版本对照。


Motif 使用 60 秒周期。counts 的字段按 guided 和 studio 前缀分开。校验各入口的首次解析、最终结果、终态入队和费用覆盖各自合计等于结束数。两次快照的请求开始数与结束数可不同。按首稿和最终结果的组合在本机交叉核对费用，日报保留各入口的已知用量金额和覆盖分母。Murmur 仍沿用原有窗口结构。
