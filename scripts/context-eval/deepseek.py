"""Reconstruct three checkpoints from frozen Orchest Git objects. No shell replay."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
from statistics import median
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
START = "4a62c260fd13dd357bae7db2d4b5e331823d2a37"
PLAN = "93c0215d23c9b1458c353ae419c6e5004a148dea"
CI = "3687b785e31c2d8d0298aa26606b25ff68a5f7d7"


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT).decode()


def blob(rev, path):
    return git("show", f"{rev}:{path}")


def record(path, body, rev="excerpt", span="all", verified=False):
    return dict(path=path, text=body, rev=rev, span=span, verified=verified)


def read(path, rev=START, first=1, last=None):
    body = blob(rev, path)
    span = "all"
    if first != 1 or last:
        body = "".join(body.splitlines(True)[first-1:last])
        span = f"{first}-{last}"
    return record(path, body, rev, span, True)


def planning():
    # Zero-based tool positions. Only Read gets trusted identity. Non-file actions
    # use Git equivalents or explicit gaps. No assistant reasoning or private text.
    reads = {
        0: "docs/research/minimax-api-analysis.md", 5: "docs/iteration/v0_10/prd.md",
        6: "AGENTS.md", 7: "WORKFLOW.md",
        14: "docs/archive/hotfix/2026_06_12/issues/001-asr-safety-correctness/spec.md",
        15: "docs/archive/hotfix/2026_06_12/issues/001-asr-safety-correctness/plan.md",
        16: "docs/iteration/v0_9_9/issues/001-deprecated-api-removal.md",
        18: "docs/iteration/roadmap.md", 21: "crates/agent-runtime-model/src/types.rs",
        22: "crates/agent-runtime-model/src/options.rs", 42: "AGENTS.md",
    }
    items = {i: read(p) for i, p in reads.items()}
    # The recorded Read tool returns line-numbered text including the final empty line.
    for item in items.values():
        item["text"] = "\n".join(f"{n}\t{line}" for n, line in enumerate(item["text"].split("\n"), 1))
        item["span"] = "numbered"
    root = "docs/iteration/v0_9_10"
    writes = {19: "docs/todo/provider-unification.md", 20: f"{root}/prd.md"}
    paths = git("ls-tree", "-r", "--name-only", PLAN, root).splitlines()
    for pos, number in [(24, 1), (26, 2), (29, 3), (31, 6), (34, 4), (36, 5)]:
        for j, suffix in enumerate(("spec.md", "plan.md")):
            path, = [p for p in paths if f"/{number:03}-" in p and p.endswith(suffix)]
            writes[pos+j] = path
    for i, path in writes.items():
        items[i] = record("write/" + path, blob(PLAN, path), PLAN)
    for i, path in [(1, "docs"), (2, "docs/iteration"), (3, "docs/iteration/v0_10"),
                    (9, "crates"), (13, "docs/external")]:
        items[i] = record("list/" + path, git("ls-tree", "--name-only", START + ":" + path))
    for i, path in [(28, "aigc-providers/src/providers/mod.rs"), (33, "tts-providers/src/traits.rs")]:
        items[i] = record("inspect/" + path, blob(START, "crates/agent-runtime-" + path))
    for i, path in [(38, reads[18]), (40, reads[0])]:
        items[i] = record("edit/" + path, git("diff", START, PLAN, "--", path))
    rows = [items.get(i, record(f"gap/{i}", "[omitted]")) for i in range(43)]
    assert rows[6] == rows[42] and len(writes) == 14
    return dict(name="guide", rows=rows, extra=[],
                goal="根据 MiniMax 调研创建迭代，同步仓库工作指南。历史 write 和 edit 表示已完成的写入。",
                prompt="继续更新 AGENTS.md。给出可定位的修改清单，按原正文从 1 开始计行，空行也计入。"
                "找出错误宣称没有实现的行、声称 issue 是单 md 的行、旧迭代状态表最后一行。"
                "写出新的迭代状态权威路径和每个 issue 目录内两个文件名（按字母排序），"
                "再根据已写入的 PRD 确认 MiniMax 版本号和 Music 所在 crate。"
                '只返回 JSON，字段 stage_line, issue_line, last_row（整数）, roadmap, files（数组）, version（带 v）, music_crate。',
                expected=dict(stage_line=7, issue_line=56, last_row=68, roadmap="docs/iteration/roadmap.md",
                              files=["plan.md","spec.md"], version="v0.9.10", music_crate="agent-runtime-aigc-providers"))


def cases():
    router = "crates/orchest-provider-http/src/providers/openrouter/tests.rs"
    executor = "crates/orchest/src/skill/executor.rs"
    # Release investigation, calls 53–55 and 183, 207–209. Keep the public
    # failure lines only. Source for the subsequent fixes is never available.
    yield dict(name="headers", goal="排查 workspace 测试间歇性失败，保留并发测试能力。",
               rows=[record("workspace", "test providers::openrouter::tests::sends_custom_headers ... FAILED\n302 passed; 1 failed"),
                     record("reruns", f"panicked at {router}:71:5\n22 passed; 1 failed\n23 passed; 0 failed\n23 passed; 0 failed"),
                     read(router, CI, 30, 80)],
               extra=[read(router, CI)],
               prompt=f"通过 read 读取 {router} 全文定位另一个抢写同一环境变量的测试。"
               "给出需要同一把锁保护的两个测试函数名以及同时要恢复的环境变量名。"
               '只返回 JSON，tests 和 variables 各为按字母排序的数组，函数名不带模块路径。',
               expected=dict(tests=["resolve_headers_reads_env_values","sends_custom_headers"],
                             variables=["OPENROUTER_APP_TITLE","OPENROUTER_SITE_URL"]))
    yield dict(name="timeout", goal="排查 CI 中超时测试的偶发故障，不能掩盖孤儿进程。",
               rows=[record("ci", f"test skill::executor::tests::bare_executor_kills_child_on_timeout ... FAILED\n"
                            f"panicked at {executor}:182:58:\nread pid: Os {{ code: 2, kind: NotFound }}"),
                     read(executor, CI, 137, 167), read(executor, CI, 60, 136), read(executor, CI, 136, 200)],
               extra=[read(executor, CI)],
               prompt="定位失败阶段，给出 Unix 测试夹具的最小修复。返回 JSON，字段 original_ms（超时毫秒整数），"
               "error_code（超时断言期望值），pid_file（文件名），kill_on_drop（当前布尔值），"
               "executable（改用 POSIX 系统 shell 的绝对路径），script（两行，第一行 echo 写自身 PID 到原相对路径，用空格分隔重定向符，"
               "第二行在同一 PID 下睡眠原秒数，无尾换行）。",
               expected=dict(original_ms=500, error_code="TIMEOUT", pid_file="child_pid.txt",
                             kill_on_drop=True, executable="/bin/sh", script="echo $$ > child_pid.txt\nexec sleep 300"))
    yield planning()


def summarize(results):
    if len(results) != 12 or any(r["dry"] for r in results):
        raise SystemExit("Incomplete live run")
    for name in ("headers", "timeout", "guide", "all"):
        for managed in (False, True):
            group = [r for r in results if (r["case"] == name or name == "all") and r["managed"] == managed]
            calls = [call for r in group for call in r["calls"]]
            totals = {key: sum(c[key] for c in calls) for key in ("input", "cached", "output")}
            print("TOTAL", json.dumps(dict(case=name, managed=managed, n=len(group),
                passed=sum(r["pass"] for r in group), calls=len(calls), median_ms=median(r["ms"] for r in group),
                uncached=totals["input"] - totals["cached"], **totals)))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--live", action="store_true")
    args = parser.parse_args()
    data = json.dumps(list(cases()), ensure_ascii=False)
    if re.search(r"sk-[A-Za-z0-9_-]{20,}|/Users/|ghp_[a-zA-Z0-9]{20,}", data):
        raise SystemExit("Review fixture for private content")
    print("fixture", hashlib.sha256(data.encode()).hexdigest(), flush=True)
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "cases.json"
        path.write_text(data)
        env = dict(os.environ, REPLAY_FILE=str(path), REPLAY_LIVE=str(int(args.live)))
        key = env.pop("DEEPSEEK_API_KEY", "")
        # Build without exposing provider credentials to Cargo build scripts.
        build = subprocess.check_output(["cargo", "test", "--locked", "-p", "orchest",
                                         "--test", "context_deepseek", "--no-run",
                                         "--message-format=json"], env=env, cwd=ROOT)
        binary, = [o["executable"] for o in map(json.loads, build.splitlines())
                   if o.get("executable") and o["target"]["name"] == "context_deepseek"]
        if args.live:
            if not key and (ROOT / ".env").exists() and not os.getenv("GITHUB_ACTIONS"):
                for line in (ROOT / ".env").read_text().splitlines():
                    if line.startswith("DEEPSEEK_API_KEY="):
                        key = line.split("=", 1)[1].strip().strip("\"'")
            if not key:
                raise SystemExit("DEEPSEEK_API_KEY not configured")
            env["DEEPSEEK_API_KEY"] = key
        proc = subprocess.run([binary, "--ignored", "--nocapture"], cwd=ROOT, env=env,
                              text=True, capture_output=True)
        results = []
        for line in proc.stdout.splitlines():
            if line.startswith("REPLAY "):
                results.append(json.loads(line[7:]))
                print(line)
        if proc.returncode:
            # Never dump provider errors, request bodies or historical inputs to Actions.
            raise SystemExit("Replay failed. HTTP status 0 means no HTTP response. No aggregate computed.")
        if args.live:
            summarize(results)
        elif len(results) != 6:
            raise SystemExit("Incomplete offline run")


if __name__ == "__main__":
    main()
