# P3.0 验证记录

[验收范围](spec.md) · [领域决策](../../execution-evidence.md) · [此前的正式包与宿主验证](../016-registry-070/spec.md)

## 同一份 SQLite 会话，三种问题

从独立 Cargo 消费者运行[原始双回答实验](../../../../research/orchest-result-probe.md)，锁定三个生态的 0.7.0。脚本模型，单次运行，在第一段执行中送入 FollowUp B。主流读完后取根结果，关停写入方，重开读者。每组再用 Python 和 Node 分别打开同一个文件。没有请求真实提供方或访问业务数据。

| 观察 | 三组结果一致的部分 | 能回答的问题 |
|---|---|---|
| Rust 主流 RunCompleted 与根 outcome | 只返回 B 的 second-done | 这次等待最后拿到什么 |
| Rust 普通 snapshot 与 inspect | 普通快照可读事件，检查报告只描述最后终态，两者 durable_seq 为空 | 读者看到了什么 |
| Rust input_snapshot 内已确认的 RunEnded | A 在 15，B 在 20，确认到 20 | 当前实例哪些输出已有提交依据 |
| Python、Node inspect 与 reliable input 查询 next | completed，末终态 20，检查水位为空，回执终态 20、确认到 20。两种返回值均无 A、B 正文 | 指定输入是否完成 |

序号是本次样本值。测试比较实际位置。固定分母为两个已提交的成功结果，Rust 按确认范围读到 2/2，根结果覆盖 1/2。两端检查和回执接口是元数据接口，不能用来导出正文。这个比例只检验信息损失。

| 2,000 行日志，max_output_tokens = 64 | A 的回答 | 模型可见的工具结果与宿主事件 | 尾部 FAIL-947 |
|---|---|---|---|
| Raw | first-cut | 都截断 | 两处都丢失 |
| Summary | first-ref | 都有短摘要和 log-v1 | 可从宿主原件验证 |
| Split | first-ref | 模型有短引用，宿主收到的长详情被截断 | 可从宿主原件验证 |

Summary 和 Split 删除原件后仍可读到 A 的历史回答。引用仍在，原件的可用性已改变。对缺失原件做降级展示，禁止通过再次执行工具补齐。

## 复现正式包探针

在安装了 Rust、Python 3.12、Node、npm 和 uv 的环境，从 macOS 或 Linux 的仓库根目录用 Python 运行下段。只在临时目录安装和构建，首次需要访问注册表。原实验保留身份、截断、删除与回执断言。额外断言检查根结果及两种语言的读数。fixture 中的版本、字符串和小整数只用于此次断言。

~~~python
from pathlib import Path
from tempfile import TemporaryDirectory
import os, subprocess

doc = Path("docs/research/orchest-result-probe.md").read_text()
marker = chr(96) * 3
src = doc.split(marker + "rust\n", 1)[1].split("\n" + marker, 1)[0]
assert src.count("h.wait().await;") == src.count("assert_eq!(ended.len(), 2);") == 1
src = src.replace("h.wait().await;", """
        match h.outcome().unwrap() {
            orchest::run::RunOutcome::Completed { output, .. } =>
                assert_eq!(output, json!("second-done")),
            other => panic!("{other:?}"),
        }
        h.wait().await;""").replace("assert_eq!(ended.len(), 2);", """
        assert_eq!(ended.len(), 2);
        for (proc, script) in [(std::env::var("SDK_PY").unwrap(), "read.py"),
                               ("node".into(), "read.cjs")] {
            let o = std::process::Command::new(proc).arg(script).arg(&db).output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            let row: Value = serde_json::from_slice(&o.stdout).unwrap();
            assert_eq!(row, json!(["completed", ended[1].0, null, ended[1].0, durable]));
            println!("{mode:?} {script} {row}");
        }""")
with TemporaryDirectory() as tmp:
    p = Path(tmp)
    def run(*args, **kw):
        subprocess.run(args, cwd=p, check=True, **kw)
    (p / "Cargo.toml").write_text("""
[workspace]
[package]
name = "probe"
version = "0.0.0"
edition = "2021"
[features]
default = ["sqlite-session"]
sqlite-session = ["orchest/sqlite-session"]
[dependencies]
orchest = { version = "=0.7.0", features = ["session-evidence"] }
async-trait = "0.1"
tokio = { version = "1", features = ["full"] }
serde_json = "1"
tempfile = "3"
""")
    (p / "tests").mkdir()
    (p / "tests/cross.rs").write_text(src)
    (p / "read.py").write_text('''
import asyncio, importlib.metadata, json, sys
from orchest import inspect_session, reliable_input

async def main():
    assert importlib.metadata.version("orchest-py") == "0.7.0"
    cfg = dict(session_id="s", sqlite_path=sys.argv[1])
    report = await inspect_session(cfg)
    address = (await reliable_input(cfg, dict(command="inspect")))["receipt"]["address"]
    query = dict(command={"query": "next"}, address=address)
    receipt = (await reliable_input(cfg, query))["receipt"]
    data = json.dumps([report, receipt])
    assert not any(t in data for t in ("first-ref", "first-cut", "second-done"))
    terminal = report["terminal"]
    print(json.dumps([terminal["kind"], terminal["seq"], report["durable_seq"],
                      receipt["status"]["terminal"], receipt["durable"]]))

asyncio.run(main())
''')
    (p / "read.cjs").write_text('''
const { inspectSession, reliableInput } = require("orchest-sdk")
const assert = require("node:assert/strict")

async function read() {
  assert.equal(require("./node_modules/orchest-sdk/package.json").version, "0.7.0")
  const cfg = { sessionId: "s", sqlitePath: process.argv[2] }
  const report = await inspectSession(cfg)
  const { receipt: { address } } = await reliableInput(cfg, { command: "inspect" })
  const { receipt } = await reliableInput(cfg, { address, command: { query: "next" } })
  const encode = data => JSON.stringify(data, (_, v) => typeof v === "bigint" ? Number(v) : v)
  assert(!/first-ref|first-cut|second-done/.test(encode([report, receipt])))
  const { terminal } = report
  console.log(encode([terminal.kind, terminal.seq, report.durable_seq,
                      receipt.status.terminal, receipt.durable]))
}
read().catch(e => { console.error(e); process.exitCode = 1 })
''')
    py = str(p / "venv/bin/python")
    run("uv", "venv", "--python", "3.12", "venv")
    run("uv", "pip", "install", "--python", py, "orchest-py==0.7.0")
    run("npm", "install", "--no-audit", "--no-fund", "--registry=https://registry.npmjs.org", "orchest-sdk@0.7.0")
    run("cargo", "test", "--test", "cross", "--", "--nocapture",
        env=dict(os.environ, SDK_PY=py))
~~~

## 独立反例，格式通过也会漏结果

沿用两份答案的数量，独立构造最小文档，不将 RunEnded 直接当成模型 Step。用 [ATIF Python 校验器](https://atif.harborframework.com/guides/quickstart)运行下段，可将其保存为 check.py 后执行 `uv run --no-project --python 3.12 --with 'atif[pydantic]==2.0.0' check.py`。

~~~python
import json
from importlib.metadata import version
import atif

assert version("atif") == "2.0.0"

def check(answers, start=1):
    records = [
        {"type": "meta", "meta": {"schema_version": "ATIF-v2.0", "document_type": "trajectories"}},
        {"type": "trajectory", "trajectory_id": "path", "trajectory": {
            "agent": {"name": "fixture"}, "step_count": len(answers), "first_step_id": 1}},
    ]
    for i, value in enumerate(answers, start):
        records.append({"type": "step", "trajectory_id": "path", "step": {
            "step_id": i, "source": "agent", "content": [{"type": "text", "text": value}]}})
    return atif.validate("".join(json.dumps(r) + "\n" for r in records).encode())

assert not check(["A", "B"])
assert not check(["B"])
assert "non-contiguous-step-id" in {f.rule_id for f in check(["B"], start=2)}
~~~

前两份各自声明正确的步数并从 1 编号，官方校验均为零发现。第三份声明从 1 开始、实际从 2 开始，校验报错。只有借助源端的预期集合才能发现第二份相对于「覆盖 A+B」的缺失。若消费请求仅要 B，则单独交付 B 合理。真实适配还要按源引用核对重复、遗漏、分支及脱敏范围。本实验没有构建转换器或认证完整 ATIF 支持。
