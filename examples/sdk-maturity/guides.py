"""Execute public quickstarts and conditional resume examples in the consumer."""
import asyncio
import json
import os
import re
import subprocess
import sys
import threading
from collections import Counter
from http.server import ThreadingHTTPServer
from pathlib import Path
from textwrap import indent

from orchest import Agent, AgentError, inspect_session

from check import DeliveryHandler

ROOT = Path(sys.argv[1])
GUIDE = ROOT / "docs/guide"
SESSION = {"sqlite_path": "sessions.sqlite", "session_id": "example"}


def snippet(file, heading, language):
    section = file.read_text().split(heading + "\n", 1)[1]
    section = re.split(r"^#+ ", section, maxsplit=1, flags=re.M)[0]
    fence = r"^(?:`{3}|~{3})"
    match = re.search(fence + language + r"\n(.*?)\n" + fence, section, re.M | re.S)
    assert match, (file, heading, language)
    return match[1] + "\n"


def replace_once(code, marker, replacement):
    assert code.count(marker) == 1, marker
    return code.replace(marker, replacement)


def build(url):
    # Preserve the published setup and prompts. Redirect only the provider endpoint.
    readme = ROOT / "README.md"
    py = snippet(readme, "### Python", "python")
    ts = snippet(readme, "### TypeScript", "typescript")
    py = replace_once(py, 'api_key_env="ANTHROPIC_API_KEY",',
                      f'api_key_env="ANTHROPIC_API_KEY", api_url="{url}",')
    ts = replace_once(ts, 'apiKeyEnv: "ANTHROPIC_API_KEY",',
                      f'apiKeyEnv: "ANTHROPIC_API_KEY", apiUrl: "{url}",')
    Path("first.py").write_text(py)
    Path("first.ts").write_text(ts)

    for name, heading in [("preview", "## 5. 消费事件"), ("reopen", "### 先检查，再显式继续")]:
        body = snippet(GUIDE / "sdk-python.md", heading, "python")
        setup = py.split("async def main", 1)[0]
        Path(name + ".py").write_text(
            setup + "import sys\nasync def main(continue_requested):\n" + indent(body, "    ")
            + '\nasyncio.run(main("--continue" in sys.argv))\n')
        body = snippet(GUIDE / "sdk-typescript.md", heading, "typescript")
        if body.startswith("import "):
            imports, body = body.split("\n", 1)
        else:
            imports = ""
        setup = ts.split("async function main", 1)[0]
        Path(name + ".ts").write_text(
            setup + imports + "\nasync function main(continueRequested: boolean) {\n"
            + body + '}\nmain(process.argv.includes("--continue"));\n')
    subprocess.run(["./node_modules/.bin/tsc", "--strict", "--target", "es2022",
                    "--module", "node16", "--types", "node", "first.ts", "preview.ts",
                    "reopen.ts"], check=True, timeout=90)

    def rust(heading):
        return snippet(GUIDE / "quickstart.md", heading, "rust")

    bins = Path("src/bin")
    bins.mkdir(parents=True)
    main = rust("## 7. 完整代码")
    provider = replace_once(rust("## 3. 配置 provider"), "api_url: None,",
                            f'api_url: Some("{url}".into()),')
    main = replace_once(main, "// 第 3 节的 provider", provider)
    first = replace_once(main, "// 第 4 节的工具定义", rust("## 4. 注册一个 tool"))
    first = replace_once(first, "// 第 5 节的启动与事件循环", rust("## 5. 启动 run + 监听事件"))
    first = replace_once(first, "// 第 6 节的根结果", rust("## 6. 等待完成"))
    (bins / "first.rs").write_text(first)
    direct = snippet(GUIDE / "model-protocols.md", "## 已知自部署端点，直接绑定", "rust")
    (bins / "direct.rs").write_text(
        replace_once(direct, "https://gateway.example/team/v1", url + "/team/v1"))
    reopen = """
        let path = std::path::PathBuf::from("sessions.sqlite");
        let registry = orchest::tool::registry::ToolRegistry::new();
        let config = orchest::run::AgentConfig::builder("assistant", "anthropic/claude-sonnet-4-6")
            .system_prompt("You are a helpful assistant.").build()?;
        let continue_requested = std::env::args().any(|a| a == "--continue");
        {
    """ + rust("#### 只读检查与条件恢复") + "}"
    (bins / "reopen.rs").write_text(replace_once(main, "// 第 5 节的启动与事件循环", reopen))
    output = subprocess.check_output(["cargo", "build", "--locked", "--bin", "first",
                                      "--bin", "reopen", "--bin", "direct", "--message-format=json-render-diagnostics"],
                                     text=True, timeout=180)
    return {item["target"]["name"]: item["executable"]
            for item in map(json.loads, output.splitlines()) if item.get("executable")}


def invoke(command, scenario, expected_requests=1):
    server.scenario = scenario
    before = server.calls.copy()
    proc = subprocess.run(command, text=True, capture_output=True, timeout=30)
    assert server.calls - before == Counter({scenario: expected_requests}), (command, proc, server.calls)
    if scenario in ("cut", "blank", "failed"):
        assert proc.returncode and not proc.stdout, proc
        if scenario == "cut":
            assert "MaxTokens" in proc.stderr, proc
        if scenario == "blank":
            assert "empty or non-text" in proc.stderr or "Unaccepted text" in proc.stderr, proc
        if scenario == "failed":
            assert "run_failed" in proc.stderr or "run failed" in proc.stderr, proc
    else:
        assert proc.returncode == 0, proc
        if scenario == "ok":
            assert proc.stdout.strip() == "done", proc
        if scenario == "inspect":
            assert "completed" in proc.stdout.lower(), proc


async def recover(clients, url):
    agent = Agent(name="assistant", model="anthropic/claude-sonnet-4-6",
                  system_prompt="You are a helpful assistant.", api_url=url, api_key="loopback")
    server.scenario = "seed"
    async with await agent.start_run("first", session=SESSION) as run:
        async for _ in run:
            pass
        assert (await run.wait())["type"] == "run_completed"
    assert server.calls["seed"] == 1
    observation = (await inspect_session(SESSION))["observation"]
    address = {key: observation[key] for key in ("scope", "instance", "session_id")}
    page = await catch_up(SESSION["sqlite_path"], address)
    assert [r["outcome"]["output"] for r in page["results"]] == ["done"]
    for turn, (language, command) in enumerate(clients.items(), 1):
        invoke(command, "inspect", 0)
        assert (await inspect_session(SESSION))["observation"] == observation
        invoke([*command, "--continue"], "resume")
        page = await catch_up(SESSION["sqlite_path"], address, page["through"])
        result, = page["results"]
        assert result["outcome"] == {
            "kind": "completed", "stop_reason": "EndTurn", "output": f"answer-{turn}",
        }, result
        try:
            async with await agent.resume_session({**SESSION, "observation": observation}, "stale"):
                raise AssertionError("accepted stale observation")
        except AgentError as error:
            assert error.code == "session_stale_observation", error
        observation = (await inspect_session(SESSION))["observation"]
        assert observation["seq"] == page["through"]
        print(language, "inspection + resume + readback + stale observation OK")
    assert server.calls == Counter(ok=6, cut=4, blank=4, failed=4, seed=1, resume=len(clients))


if __name__ == "__main__":
    os.environ["GATEWAY_API_KEY"] = "loopback"
    os.environ["ANTHROPIC_API_KEY"] = "loopback"
    Path("readback.py").write_text(snippet(GUIDE / "committed-results.md", "## 最短接入", "python"))
    from readback import catch_up

    with ThreadingHTTPServer(("127.0.0.1", 0), DeliveryHandler) as server:
        server.calls = Counter()
        endpoint = f"http://127.0.0.1:{server.server_port}"
        rust = build(endpoint)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            for command in [[rust["first"]], [rust["direct"]],
                            [sys.executable, "first.py"], ["node", "first.js"]]:
                for scenario in ("ok", "cut", "blank", "failed"):
                    invoke(command, scenario)
            invoke([sys.executable, "preview.py"], "ok")
            invoke(["node", "preview.js"], "ok")
            asyncio.run(recover({"Rust": [rust["reopen"]], "Python": [sys.executable, "reopen.py"],
                                 "Node": ["node", "reopen.js"]}, endpoint))
            print("Public guide requests", dict(server.calls))
        finally:
            server.shutdown()
