"""Exercise automatic routing and direct binding through tool execution and retry."""
import json
from collections import Counter
from itertools import product
from http.server import HTTPServer
from pathlib import Path
import subprocess
import sys
import tempfile
import threading

import audit

# Listing key, trusted deployment endpoint and output budget field.
ROUTES = {
    "chat": ("chat-completions", "/openai/v1/chat/completions", "max_tokens"),
    "resp": ("responses", "/openai/v1/responses", "max_output_tokens"),
    "msg": ("messages", "/anthropic/v1/messages", "max_tokens"),
}


def listing(api, blocked):
    selected, recommended, other = [ROUTES[api][0]] + [
        name for key, (name, _, _) in ROUTES.items() if key != api
    ]
    return {"data": [{
        "id": "team/fixture",
        "recommended_api": recommended,
        "capabilities": {"tools": {"supported": True}, "streaming": True},
        "api": {
            recommended: {"capabilities": {"tools": {"supported": False}}},
            other: {"capabilities": {"streaming": False}},
            selected: {"limit": {"output": 64 if blocked else 256}},
        },
    }]}


class Gateway(audit.Handler):
    def do_GET(self):
        s = self.server
        s.discovery.append(self.path)
        self.send(json.dumps(listing(s.api, s.case == "blocked" or len(s.discovery) > 1)))

    def do_POST(self):
        if self.path == "/mcp":
            return super().do_POST()
        s = self.server
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        s.inference.append((self.path, self.headers, body))
        if len(s.inference) == 2 and s.case in ("retry", "failed"):
            self.send_error(503 if s.case == "retry" else 400)
            return
        if len(s.inference) == 2 and s.case == "interrupted":
            # End after text, before the protocol's final marker.
            partial = audit.reply(s.api)[:-1]
            self.send(audit.wire(s.api, partial).replace("done", "discard"), "text/event-stream")
            return
        frames = audit.baseline if len(s.inference) == 1 else audit.reply
        self.send(audit.wire(s.api, frames(s.api)), "text/event-stream")


def verify_request(api, request, continuation, explicit):
    path, headers, body = request
    _, endpoint, limit = ROUTES[api]
    if explicit:
        assert path == "/tenant/v1/" + ("messages" if api == "msg" else "responses")
        assert headers["x-opencode-session"] is None
        assert "thinking" not in body and "reasoning" not in body
    else:
        assert path == endpoint
        assert headers["user-agent"] == "audit/1" and headers["x-opencode-session"] == "session"
    if api == "msg":
        assert headers["x-api-key"] == "dummy" and headers["anthropic-version"]
        assert headers["authorization"] is None
    else:
        assert headers["authorization"] == "Bearer dummy" and headers["x-api-key"] is None
    assert body["model"] == "team/fixture" and body["stream"] is True
    assert body[limit] == 128
    definition, = body["tools"]
    if api == "chat":
        definition = definition["function"]
    assert definition["name"] == audit.tool
    schema = definition["input_schema" if api == "msg" else "parameters"]
    assert schema["properties"]["nonce"]["type"] == "string"
    messages = body["input" if api == "resp" else "messages"]
    results = audit.tool_results(api, messages)
    if continuation:
        (call_id, output), = results
        assert call_id == "c1" and "readback-42" in json.dumps(output)
    else:
        assert not results


def exercise(binary, server, api, backend, case, policy, mode):
    server.api, server.case = api, case
    server.discovery, server.inference, server.calls = [], [], []
    with tempfile.TemporaryDirectory() as work:
        result = subprocess.run(
            [binary, api, str(server.server_port), backend, mode + "_" + case, policy],
            cwd=work, env={"NO_PROXY": "*", "no_proxy": "*"},
            stdout=subprocess.PIPE, text=True, timeout=20, check=True,
        )
        events = [json.loads(line) for line in result.stdout.splitlines()]
        journal = Path(work) / "journal"
        writes = list(map(json.loads, journal.read_text().splitlines())) if journal.exists() else []
    allowed = case != "blocked"
    discoveries = 0 if mode == "explicit" else (2 if allowed else 1)
    assert server.discovery == ["/v1/models"] * discoveries
    retried = policy == "once" and case in ("retry", "interrupted")
    assert len(server.inference) == (2 + int(retried) if allowed else 0)
    for i, request in enumerate(server.inference):
        verify_request(api, request, i > 0, mode == "explicit")
    expected = [audit.args] if allowed else []
    assert writes == (expected if backend == "local" else [])
    arguments = [c["arguments"] for c in server.calls]
    assert arguments == (expected if backend == "mcp" else [])
    effects = len(writes) + len(arguments)
    if not allowed:
        assert not events
        return False, effects
    accepted = case == "ok" or retried
    assert events.pop() == {"accepted": accepted}
    counts = Counter(k for e in events for k in e)
    assert counts["ToolDispatched"] == 1
    assert counts["ApprovalRequested"] == int(backend == "mcp")
    assert counts["ModelRetry"] == int(retried)
    previews = [e["ModelStreamChunk"]["delta"]["Text"]["delta"] for e in events
                if "Text" in e.get("ModelStreamChunk", {}).get("delta", {})]
    expected_text = ["discard"] if case == "interrupted" else []
    if accepted:
        expected_text.append("done")
    assert previews == expected_text, previews
    assert counts["RunCompleted"] == int(accepted)
    assert counts["RunFailed"] == int(not accepted)
    if retried:
        assert server.inference[1][2] == server.inference[2][2]
    return accepted, effects


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions required")
    if len(sys.argv) == 2:
        binary = Path(sys.argv[1]).resolve()
    else:
        artifacts = map(json.loads, Path("build.jsonl").read_text().splitlines())
        binary, = (item["executable"] for item in artifacts
                   if item.get("executable") and item["target"]["name"] == "protocol_audit")
    with HTTPServer(("127.0.0.1", 0), Gateway) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        cases = ("ok", "retry", "interrupted", "failed", "blocked")
        for mode, policy in product(("route", "explicit"), ("off", "once")):
            apis = ROUTES if mode == "route" else ("resp", "msg")
            totals = Counter()
            for api, backend, case in product(apis, ("local", "mcp"), cases):
                try:
                    accepted, effects = exercise(binary, server, api, backend, case, policy, mode)
                except Exception as error:
                    raise RuntimeError((mode, api, backend, case, policy)) from error
                totals.update(tasks=1, accepted=int(accepted), requests=len(server.inference),
                              effects=effects, discoveries=len(server.discovery))
            print("routing" if mode == "route" else mode, policy, json.dumps(totals, sort_keys=True))
        server.shutdown()
