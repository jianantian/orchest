# P3 阶段收口 · SDK 交付与接手边界

[#507](https://github.com/jianantian/orchest/issues/507) · [计划](plan.md) · [领域模型](../../execution-evidence.md)

## 背景

任务历史、可恢复的会话和交换文档服务不同读者。前期“仓外适配器”的说法容易被理解为宿主还需部署一项服务，也没有说清楚 SDK 和宿主各自负责哪段转换。

## 目标与范围

按已有交付与三种消费场景收口。复验 P3.4 中可在隔离环境判断的接手条件，保留真正跨 Runtime 业务验收的证据要求。保持 SDK 接口和发布状态不变。

## 验收条件

- [x] 能区分正式包、主线、可选参考程序和宿主仍须提供的能力。明确日常读历史和按需导出的关系、版本和维护方。
- [x] 复验三个场景、断线与交接边界。记录已验证部分和不能据此作出的结论。
- [x] 路线图写明本阶段的停止条件和重启条件，不以格式校验代替产品验收。

## 阶段结论

**SDK 侧到此收口。** galac 可以直接用原生记录维护任务历史。只有需要与其他工具交换 ATIF 文件时，才需要选定交换版本、生成文件并核对。未增加服务、公共 API 或新发布包。

| 使用者要做的事 | 当前交付 | 仍由宿主决定 |
|---|---|---|
| 运行、取消、恢复，查一次模型尝试 | 0.7.0 的运行与 Session 契约、Rust 适配器尝试身份和可选证据 | 绑定任务、权限和调用准入，区分原始获准者与后续重复请求 |
| 断线后补读多份已提交回答 | 主线已合入[三端只读查询](../../../../guide/committed-results.md)和 [SQLite 兼容调整](../019-sqlite-compat/spec.md)，0.7.0 正式包未包含 | 预先启用持久化，按实例及确认范围读取，保存消费位置 |
| 查整个任务经历了什么 | SDK 提供本次执行的事实和出处。[诊断指南](../../../../guide/host-diagnostics.md)说明如何核对失败、重试和证据缺口 | 编排跨 Runtime 历史、原件引用、交接、产物验收及账单 |
| 给评测工具一份轨迹文件 | Orchest 仓库维护[可选 ATIF v2.0 导出示例](../../../../../examples/atif/README.md)及回归，未独立发包 | 选择受众、版本和披露范围。galac 草案的 v1.8 与本例尚未做直接互读验证 |

## 接手条件复验

- **普通任务。** [三端补读测试](../../../../../crates/orchest/tests/committed_results.rs)含安装包交叉读取通过。复用 [P3.2 隔离数据](../020-atif/verification.md)，Raw、Summary、Split 每份先取确认上界 15，再取 20 两次。在各自固定实例内按终态序号去重，依次得到 1、2、2 份结果。缩小为只允许结构的范围后，新文档通过核对，原正文文档被拒绝。三份源库的校验和均未变。已交付的副本仍需宿主管理。
- **对话和委托。** [三场景测试](../../../../../crates/orchest/tests/host_completion.rs)四项通过，覆盖普通回答、对话引用与正文、中断预览、指定工具回执与根结束。Python 与 Node 预览重放通过。模型返回、终态与宿主接纳依旧分开判定。另复跑五项尝试测试和 ATIF 示例的两项 Rust、七项 Python 测试。
- **galac 宿主。** 沿用 [P3.3 隔离副本](../021-attribution/verification.md)。在 galac-server 的 lib 测试内筛选 recorded_binding_handoff、changed_project_context_reseeds、plan_handoff_、cross_runtime_omp_auto、original_resolution_rechecks_cross_runtime、terminal_retirement_retries_unknown、avatar_stream_discards_partial_lines、shared_owner_records_completion、closed_event_channel_records_unknown，13 项通过。覆盖原目标与连接变更、工作区材料变化、跨 Runtime 再确认、未决停止、迟到结束和断流。使用测试替身，其中部分与前序测试重叠。

## 停止条件与后续

本次证明各处能按原有边界独立处理变化。尚未在同一个真实任务中验证从 Orchest 切换到另一个 Runtime、接收迟到更正并再次接手的全过程。未重跑 [P2.0 记录的两项宿主平台失败](../011-host-completion/spec.md)，也未比较生产首过率及实际账单。P3.4 的业务验收仍开放。

下一次由具体任务触发。固定工作区版本、权限及验收标准，对照只提供最近结果与额外提供授权依据，检查错误续接、重复执行、误报成功和接入成本，再比较首过率和每项合格交付的累计费用。需要跨工具交换时先协商 ATIF 版本。只有反复出现且宿主无法从公开接口取得的原生事实缺口，才重新评估 SDK 增量。
