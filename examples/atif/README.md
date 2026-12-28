# 从已确认的 Session 导出 ATIF v2

Orchest 在本仓库维护这个**可选的文件导出示例**。运行、恢复、日常查询和交接都可以直接使用原生记录，无需部署服务、安装 ATIF 或额外写一份日志。仅在需要把一段执行交给评测或复查工具时运行本例。

例如一轮运行留下两份已提交回答，宿主可以直接补读两份回答。若要给外部评测工具一份文件，宿主先选定可披露的范围，[Rust 读取端](src/main.rs)从 Session 取出获准的事实，[Python 转换端](adapter.py)将消息、工具调用和结果映射到 [ATIF v2.0](https://atif.harborframework.com/spec/v2.0)，校验后输出一个 `.atif.jsonl` 文件。

本例随源码提供。0.7.0 正式包可以写出源会话，编译本例使用 0.8.0 起提供的[只读结果查询](../../docs/guide/committed-results.md)和可选的 `atif` 特性。只有 Python 转换端需要 ATIF 依赖。接收端须支持目标版本。文件不包含可恢复的运行状态，也不会自动合并多个运行时的任务历史。

## 先用合成数据跑通

在仓库根目录执行。依赖只装进临时环境。

```bash
work=$(mktemp -d)
python3.12 -m venv "$work/venv"
export ATIF_PYTHON="$work/venv/bin/python"
"$ATIF_PYTHON" -m pip install 'atif[pydantic]==2.0.0'
bash scripts/check-atif.sh
```

测试在临时 SQLite 文件创建多动作、未知结果和迟到结果，覆盖固定上界重读、同名重建、分叉与撤权。无需 API 密钥。

## Rust SDK 直接生成

产品接入可直接启用 [Rust 的 atif 功能](../../docs/guide/trajectories.md)，无需 Python。使用下方相同的选择文件，在数据库路径后加 `--atif` 即可把单份 ATIF 文档写到标准输出。

```bash
cargo run --locked -q -p orchest-atif-example -- "$db" --atif < "$selection"
```

下方不带开关的路径继续供独立核对授权事实和多段组合使用。SDK 生成的文档已经是 JSONL，无需再送入 Python 转换程序。

## 宿主如何使用

宿主先验证访问资格，从自己保存的绑定取得数据库路径、地址和已确认的 `through`。本例只处理同一不可变实例的 `1..=through` 前缀。读取进程需要有权在本地处理完整快照，包括后续事件和终态正文。**不能把请求方提供的地址、路径或白名单直接作为授权。**

为每个来源分配独立的、不含业务信息的 `segment` 标识，并在宿主保管反查关系。由宿主生成以下形状的受限输入文件。示意值需替换为真实绑定。

```json
{
  "segment": "segment-1",
  "address": {
    "scope": "host-stored-scope",
    "session_id": "host-stored-session",
    "instance": "00000000-0000-0000-0000-000000000001"
  },
  "through": 20,
  "text": [3, 13, 16, 18],
  "tools": ["logs"],
  "outputs": [10]
}
```

- 最小授权允许披露结构、序号、结束分类及缺口。省略三个列表时不传消息正文、工具名或返回内容。若结构也不可见，宿主应拒绝导出。
- `text` 放行相应消息的全部普通文本块，追加输入以真正纳入时的序号为准。`tools` 按名称放行本段所有同名调用。`outputs` 按结果序号放行可关联、已派发且已返回的完整内容，非字符串转为 JSON 文本。三者都没有内容审查功能，授权前需考虑正文中的秘密。更细的脱敏应在跨越信任边界前完成。
- 不传原始调用 ID、工具参数、推理块、附件、原始错误消息和独立的终态正文。每个可见动作按段、序号、块位置标识。仅在同一执行步骤内关联。重名歧义、孤立结果或矛盾事件留下缺口。`returned` 只表示有返回，工具可能报错。外部效果仍由宿主核对。

在可信环境设置 `db` 和 `selection` 两个路径变量。源文件、输出和临时目录均须受控。以下示例通过管道传递已筛选的事实，核对后才保留最终文件。

```bash
set -euo pipefail
umask 077
read_segment() {
  cargo run --locked -q -p orchest-atif-example -- "$db" < "$selection"
}
read_segment | "$ATIF_PYTHON" examples/atif/adapter.py > "$work/pending"
read_segment | "$ATIF_PYTHON" examples/atif/adapter.py --check "$work/pending"
mv "$work/pending" "$work/segment.atif.jsonl"
```

复查或交付前重新授权，重新生成选择文件。`--check` 先用官方校验器检查，再从原生步骤还原授权事实，对照工具归属、终态位置和全部资料，最后严格比较本程序的确定性字节格式。重排键或另加字段也会被拒绝。来源必须来自可信读取端，不能从待验文件反推。授权失效时，宿主还需撤回已分发副本或限制其访问。

## 组合与限制

Python 入口每行接受一段受信任的筛选结果。多个段可同文档并列。仅当宿主能证明分叉点为已提供父段的末尾，且父前缀仍可披露时，才可给纯新增的子段指定 `fork_of`。适配器保留原步骤归属。切换 Runtime、恢复和重试都不自动产生分叉。

默认不写用量。宿主若有符合 ATIF 口径的单步输入和输出总数，可在相应事实上补充 `metrics`。累计预算、截断内容、未采集的尝试、费用和宿主验收不能由此推算。压缩和交接只记录边界。产物只用于复查，不支持原始事件重放、恢复会话、重新派发或结算。详见[验证记录](../../docs/iteration/sdk-productization/issues/020-atif/verification.md)。
