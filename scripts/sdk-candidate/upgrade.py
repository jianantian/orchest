"""Each invocation uses one installed SDK in a fresh Python process."""
import asyncio
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from importlib.metadata import version
import json
import os
from pathlib import Path
import sys
import threading

from orchest import Agent, AgentError, approval_session, reliable_input

phase, scenario, directory, fixture_file, expected = sys.argv[1:]
assert version("orchest-py") == expected
base = Path(directory)
fixture = json.loads(Path(fixture_file).read_text())
calls = base / "external"
state = base / "snapshot.json"
requests = []
cfg = {
    "sqlite_path": str(base / "db"), "session_id": "upgrade",
    "description": {"authorization_domain": "A", "policy_revision": "p", "tools": {"probe": "v1"}},
    "durable_approval": {"directory": str(base), "ttl_ms": 600000},
}


if scenario == "managed":
    resource = {"scope": "A", "generation": "1", "object": "guide", "revision": "2", "range": "all"}
    cfg["context"] = {
        "allow_history": True, "require_current": [resource],
        "facts": {"current": [resource], "values": [{"resource": resource, "text": "current-guide"}]},
    }


class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        requests.append(body)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for event, data in fixture["tool" if phase == "seed" and len(requests) == 1 else "complete"]:
            self.wfile.write(f"event: {event}\ndata: {json.dumps(data)}\n\n".encode())


def probe() -> str:
    """Write one durable effect, separate from the SDK journal."""
    with calls.open("a") as f:
        f.write("effect\n")
        f.flush()
        os.fsync(f.fileno())
    if phase == "seed" and scenario == "unknown":
        os._exit(73)
    return "ok"


async def report():
    return (await approval_session(cfg))["report"]


async def drain(run):
    async with run:
        async for _ in run:
            pass
        return await run.wait()


async def main(port):
    # A read-only compatibility check, never resume with the old SDK.
    if phase == "recheck":
        paths = [base / "db", base / "before.atif.jsonl", base / "after.atif.jsonl"]
        if calls.exists():
            paths.append(calls)
        original = {path: path.read_bytes() for path in paths}
        expected_report = json.loads((base / "rust.json").read_text())["report"]
        assert await report() == expected_report
        assert all(path.read_bytes() == data for path, data in original.items())
        assert calls.exists() == (calls in original) and not requests
        return

    agent = Agent(name="upgrade", model="anthropic/claude-sonnet-4-6",
                  system_prompt="Answer briefly.", api_key="local-test",
                  api_url=f"http://127.0.0.1:{port}", retry=False)
    agent.register_tool(probe, approval="always")
    if phase == "seed":
        end = await drain(await agent.start_run("park", session=cfg))
        assert end["type"] == "request_opened" and not calls.exists()
        view, = (await report())["approvals"]
        assert view["stage"] == "waiting"
        snapshot = {"key": view["key"]}
        if scenario == "corrected":
            edit = {"address": view["key"]["address"], "command": {"submit": {
                "id": "edit", "role": "user", "mode": {"correction": {"work": view["work"]}},
                "content": [{"Text": "correct-scope"}]}}}
            saved = await reliable_input(cfg, edit)
            assert saved["receipt"]["status"]["state"] == "accepted", saved
            snapshot.update(edit=edit, saved=saved)
        snapshot["observation"] = (await report())["observation"]
        state.write_text(json.dumps(snapshot))
        if scenario != "unknown":
            return
    snapshot = json.loads(state.read_text())
    key = snapshot["key"]
    before = await report()
    if phase != "seed":
        from orchest import read_results

        session = {"sqlite_path": str(base / "db"), "session_id": "upgrade"}
        page = await read_results(session, {"address": key["address"]})
        assert page["kind"] == "page" and page["through"] == before["durable_seq"], page
        if phase == "check":
            assert page["results"][-1]["outcome"]["kind"] == "completed", page
        for reader in ("rust", "node"):
            assert {"report": before, "page": page} == json.loads((base / f"{reader}.json").read_text()), reader
        if phase == "check":
            return
    view, = before["approvals"]
    assert view["key"] == key
    if scenario == "unknown" and phase == "upgrade":
        assert view["stage"] == "unknown" and view["dispatch"] is not None, view
    else:
        assert view["stage"] == "waiting" and before["observation"] == snapshot["observation"]
    if scenario == "corrected":
        assert await reliable_input(cfg, snapshot["edit"]) == snapshot["saved"]
    action = scenario if scenario in ("deny", "cancel") else "approve"
    reply = {"key": key, "action": action, "audit": "fixture"}
    decision = await approval_session(cfg, reply)
    assert await approval_session(cfg, reply) == decision
    observation = (await report())["observation"]
    options = {**cfg, "observation": observation,
               "durable_approval": {**cfg["durable_approval"], "key": key}}
    expected_stage = {"deny": "denied", "cancel": "cancelled", "unknown": "unknown"}.get(scenario, "revalidate")
    if phase == "seed":
        expected_stage = "revalidate"
    assert (await report())["approvals"][0]["stage"] == expected_stage
    if scenario == "changed-policy":
        options["description"] = {**cfg["description"], "policy_revision": "replacement"}
    if scenario == "managed":
        # Receipt of a durable approval cannot substitute for live history access.
        for invalid in ("missing", "changed"):
            denied = options.copy()
            if invalid == "missing":
                del denied["context"]
            else:
                denied["description"] = {**cfg["description"], "policy_revision": "replacement"}
            rejected = await drain(await agent.resume_session(denied))
            assert rejected["type"] == "run_failed", rejected
            assert "context authorization" in rejected["error"], rejected
            assert not requests and not calls.exists()
            assert (await report())["observation"] == observation
    end = await drain(await agent.resume_session(options))
    # The model may finish after a synthetic tool error. That is not proof
    # of a successful side effect. Inspect the tool result and durable view.
    assert end["type"] == "run_completed", end
    assert len(requests) == 1
    body = json.dumps(requests[0])
    if scenario == "managed":
        assert body.count("current-guide") == 1
    if scenario == "corrected":
        assert body.count("correct-scope") == 1
    code = {"unknown": "TOOL_OUTCOME_UNKNOWN", "deny": "APPROVAL_DENIED",
            "cancel": "APPROVAL_CANCELLED", "changed-policy": "APPROVAL_INVALIDATED"}.get(scenario)
    if code:
        assert code in body, body
    # Replay a stale observation. No further dispatch is allowed.
    seen = len(requests)
    try:
        await drain(await agent.resume_session(options))
    except AgentError as error:
        assert error.code == "session_stale_observation", error.code
    else:
        raise AssertionError("a stale observation must fail before execution")
    after = await report()
    stage = after["approvals"][0]["stage"]
    assert stage == ("unknown" if scenario == "unknown" else "settled"), stage
    count = int(action == "approve" and scenario != "changed-policy")
    assert (calls.read_text() if calls.exists() else "") == "effect\n" * count
    assert len(requests) == seen == 1
    print(f"{scenario}: {stage}, cumulative effects={count}, candidate requests={seen}")


with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    asyncio.run(asyncio.wait_for(main(server.server_port), timeout=30))
