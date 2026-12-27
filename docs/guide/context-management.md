# 让重复读取共用一份正文

Orchest 默认沿用原来的上下文和压缩策略。显式开启后，每次调用模型前都从 Session 重建请求。十次读取同一份可核验的文件时，保留第一份正文和后续九次调用的短回执。重放仍能看到十次原始结果。

## 如何开启

先确认当前模型有权接收整段可见历史，包括旧摘要、工具结果和将要补充的数据。授权范围不同的工作区请分开使用会话。宿主负责鉴权，并在每次启动和恢复时传入稳定的授权域、策略版本和必要的工具实现版本。不要把凭据放入这些字段。

Rust 在构建 AgentConfig 后设置以下字段。

```rust
use orchest::run::context::ContextConfig;

cfg.execution_description.authorization_domain = Some("workspace-1".into());
cfg.execution_description.policy_revision = Some("p1".into());
cfg.execution_description.tools = Some([("read".into(), Some("reader-v1".into()))].into());
let grant = ContextConfig::authorized();
cfg.context = Some(grant.clone());
// 权限变化时调用 grant.revoke()。已发出的请求无法撤回。
```

Python 和 Node 在本地 SQLite 会话选项里传入相同的两个字段。下例展示补充一份已获准、且当前有效的材料。应用负责提供实际版本和内容。

```python
resource = dict(scope="workspace-1", generation="1", object="A", revision="v2", range="all")
session = {
    "sqlite_path": "run.db", "session_id": "s",
    "description": {"authorization_domain": "workspace-1", "policy_revision": "p1"},
    "context": {
        "allow_history": True, "require_current": [resource],
        "facts": {"current": [resource], "values": [{"resource": resource, "text": "正文"}]},
    },
}
```

```js
const resource = { scope: "workspace-1", generation: "1", object: "A", revision: "v2", range: "all" };
const session = {
  sqlitePath: "run.db", sessionId: "s",
  description: { authorization_domain: "workspace-1", policy_revision: "p1" },
  context: {
    allow_history: true, require_current: [resource],
    facts: { current: [resource], values: [{ resource, text: "正文" }] },
  },
};
```

## 什么时候可以省略正文

只对已派发、无需审批、明确无副作用的普通工具应用这条规则。宿主必须先核验工具的完整输出契约。工具返回的 JSON 只包含 `key` 和 `text`。例如 `{"key":["workspace-1","1","A","v2","all"],"text":"正文"}`。五个字段按顺序表示作用域、对象代次、对象、版本和范围。

在上例中给 `description.tools` 添加 `{"read":"reader-v1"}`，并在 `context.facts.reads` 中登记如下记录。将占位符替换为可信内容源给出的完整 UTF-8 正文 SHA-256 十六进制值。

```json
{
  "tool": "read",
  "input": {"id": "A", "revision": "v2"},
  "resource": {"scope": "workspace-1", "generation": "1", "object": "A", "revision": "v2", "range": "all"},
  "text_sha256": "<64 hex digits>"
}
```

调用 ID、登记参数、实际入账内容、工具版本和授权范围必须能相互印证。仅凭工具名、模型参数或相同文本无法通过。截断、缺少绑定或身份不明时保留已授权原文。正文很短、回执更长时也保留原文。模型生成的参数或工具返回的自述不能充当宿主登记。

## 权限、时效与回退

- `required` 固定要保留的版本。比较版本时把两版都列入。`require_current` 还需要 `facts.current` 确认有效性。缺失信息可通过 `facts.values` 单独提供。Rust 还可提供只读 `ContextSource`，每次尝试按必需资源读取，超时两秒。单次快照最多 4,096 条记录，补充正文总计最多 4 MiB。
- `facts.replacements` 只接受同一对象、代次和范围的显式版本替代。`invalid_ranges` 标注局部失效。`evidence` 按 Session 中的结果序号绑定依赖和到期时间（Unix 毫秒）。过期结论标为历史信息，不自动重跑工具。
- 同一作用域、对象、代次、范围仅接受一个当前版本。静态配置和动态来源冲突时请求会停止。需要比较两版时，旧版用 `required` 固定。要求当前观察时，只有过期结果不足以继续。某天局部失效后，依赖整周的结论需重新核验。若其他天具有独立证据，可分别声明其范围和有效版本。
- 替换只作用于匹配的历史观察。旧键未匹配时仍可能出现获准的原文。不能靠替换或摘要撤回授权。Rust 宿主发现撤权应立即调用 `revoke()`。SDK 在转发流片段和接受模型结果时复核授权与本轮证据期限。调用已发送的输入、此前已交付或入队的事件以及单独启用的证据采集不能据此撤回。业务结果发布前仍须检查授权、当前目标和未决操作。
- `allow_fork` 默认关闭。只在所有需要父历史的工具及接收者均有权查看时开启。Fork 还会过滤父级系统指令和未完成的调用组。只需要传业务约束时，用 Fresh 并把必要文字放入委派输入。
- `before_model` 可以在前后添加普通消息。删除正文、打散调用组或更改受保护内容会终止请求。每次重试重新检查。临时回执和补充视图不追加到会话历史。另行启用的请求证据采集可能包含实际发送内容，应单独控制访问。
- `allow_summary` 默认关闭。Rust 还须配置压缩器。只在候选保留原始历史、没有固定资料和依赖证据时允许摘要兜底。否则窗口不足会返回 `ContextWindowExceeded`。缺少授权或必需材料会收到失败事件，绑定配置解析失败返回 `invalid_context`。
- 新会话省略 `context` 即可关闭。已启用的会话在 Session v2 的 ExecutionDescribed 策略指纹上带有 `context-v1:` 标记。恢复时需重新提供同域同策略的授权。切换接收者需重新确认权限，切换策略或退出模式应使用新会话。旧 SDK 无法执行这个检查，请同步升级所有读写端。

[验证数据与复现步骤](../iteration/context-management/verification.md)

## 何时可以采用模型输出

流、`MessageEnded` 和 `ModelCallCompleted` 分别用于呈现与计量。不要据此执行外部动作。使用 Rust 的 `RunHandle::cancel` 取消后，正在等待的 `after_model` 可以被中断，未接纳的改写不会进入历史。不要把必须执行的收尾工作放在这个 Hook 的末尾。已经发出的事件和外部请求无法撤回。

收到 `RunCompleted` 时，按原任务核对接收者、最新输入、归属和运行状态。将并发写入可能改变的条件放进存储提交检查。若另一方已停止或接管任务，保留已有状态。重开时提供新授权和更正，从已提交记录恢复。
