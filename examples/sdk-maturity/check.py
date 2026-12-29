"""Compare three independent clients with a fixed host acceptance policy."""
import json
import os
import subprocess
import sys
import threading
from collections import Counter
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from importlib.metadata import version
from pathlib import Path

from feedback_report import read_report

CHUNKS = json.loads(Path("tests/fixtures/sdk-runtime-events.json").read_text())["complete"]
# Each row asserts the first synthetic preview, terminal category and the only deliverable.
DELIVERY = {
    "ok": ["done", "EndTurn", "done"],
    "cut": ["partial", "MaxTokens", None],
    "blank": [" ", "EndTurn", None],
    "failed": [None, "failed", None],
    "cancel": ["preview", "user", None],
    "retry": ["done", "EndTurn", "done"],
    "interrupted": ["discard", "EndTurn", "done"],
    "malformed": ["partial", "failed", None],
    "again": ["done", "EndTurn", "done"],
}


ATOMIC = {
    "valid": ["ok", "review"],
    "cut": ["atomic_incomplete", None],
    "malformed": ["invalid_json_object", None],
    "array": ["invalid_json_object", None],
    "unapproved": ["ok", None],
    "again": ["ok", "review"],
}


class AtomicHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        case = body["messages"][-1]["content"]
        self.server.calls[case] += 1
        if body.get("tools") or body.get("response_format") != {"type": "json_object"}:
            self.send_error(400)
            return
        text = {
            "malformed": "{",
            "array": "[]",
            "unapproved": '{"route":"send"}',
        }.get(case, '{"route":"review"}')
        # A valid body alone cannot establish completion.
        choice = {
            "delta": {"content": text},
            "finish_reason": "length" if case == "cut" else "stop",
        }
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        chunk = json.dumps({"choices": [choice]})
        self.wfile.write(f"data: {chunk}\n\ndata: [DONE]\n\n".encode())


class DeliveryHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        case = getattr(self.server, "scenario", None) or body["messages"][-1]["content"][0]["text"]
        calls = self.server.calls
        calls[case] += 1
        if case == "failed" or (case == "retry" and calls[case] == 1):
            self.send_error(400 if case == "failed" else 503)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for event, data in CHUNKS:
            if event == "content_block_delta":
                text = {"cut": "partial", "blank": " ", "cancel": "preview"}.get(case, "done")
                if case == "resume":
                    text = f"answer-{calls[case]}"
                if case == "interrupted" and calls[case] == 1:
                    text = "discard"
                if case == "malformed":
                    text = "partial"
                data = {"delta": {"type": "text_delta", "text": text}}
            if event == "message_delta" and case == "cut":
                data = {**data, "delta": {"stop_reason": "max_tokens"}}
            self.wfile.write(f"event: {event}\ndata: {json.dumps(data)}\n\n".encode())
            if event != "content_block_delta":
                continue
            if case == "malformed":
                self.wfile.write(b"event: message_delta\ndata: not-json\n\n")
                return
            if case == "interrupted" and calls[case] == 1:
                return
            if case == "cancel":
                # No terminal event races the cancellation triggered by the client.
                self.server.finished.wait(15)
                return


def check_feedback(path):
    report = json.loads(path.read_text())
    # The consumer checks all three package versions. Compare the Rust
    # observer's label against the independently installed Python package.
    sdk = [int(part) for part in version("orchest-py").split(".")]
    expected = {
        "schema": 1, "sdk": sdk, "synthetic": True,
        "started": 9, "active": 0, "write_errors": 0,
        "outcomes": {
            "end_turn": {"accepted": 4, "rejected": 1},
            "truncated": {"rejected": 1},
            "failed": {"unassessed": 2},
            "cancelled": {"unassessed": 1},
        },
        "events": {"model_retries": 2, "tool_dispatches": 0, "compactions": 0, "runs_with_gap": 0},
    }
    if report != expected:
        raise AssertionError(report)
    summary = read_report(path, 60)
    if summary["status"] != "observed" or summary["assessed"] != 6 or summary["review"]:
        raise AssertionError(summary)
    print("Synthetic SDK feedback", json.dumps(summary, sort_keys=True))


def check(client, command, handler, cases, retries):
    with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        server.calls = Counter()
        server.finished = threading.Event()
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            url = f"http://127.0.0.1:{server.server_port}"
            if handler is AtomicHandler:
                url += "/v1/chat/completions"
            env = os.environ.copy()
            if client == "delivery Rust":
                path = Path("fixture-feedback.json").resolve()
                env["FIXTURE_FEEDBACK_PATH"] = str(path)
            output = subprocess.check_output([*command, url, *cases], text=True, timeout=45, env=env)
            if client == "delivery Rust":
                check_feedback(path)
        finally:
            server.finished.set()
            server.shutdown()
            thread.join()
    rows = [json.loads(row) for row in output.splitlines()]
    expected = [[name, *values] for name, values in cases.items()]
    if rows != expected or server.calls != Counter([*cases, *retries]):
        raise AssertionError((client, rows, server.calls))
    print(client, len(rows), "cases,", sum(server.calls.values()), "requests")


if __name__ == "__main__":
    artifacts = [json.loads(line) for line in Path("build.jsonl").read_text().splitlines()]
    for suite, handler, cases, retries in [
        ("delivery", DeliveryHandler, DELIVERY, ["retry", "interrupted"]),
        ("atomic", AtomicHandler, ATOMIC, []),
    ]:
        (binary,) = [
            item["executable"] for item in artifacts
            if item.get("executable") and item["target"]["name"] == suite
        ]
        check(f"{suite} Rust", [binary], handler, cases, retries)
        check(f"{suite} Python", [sys.executable, f"{suite}.py"], handler, cases, retries)
        check(f"{suite} Node", ["node", f"{suite}.js"], handler, cases, retries)
