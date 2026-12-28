"""Compare three independent clients with a fixed host acceptance policy."""
import json
import subprocess
import sys
import threading
from collections import Counter
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

CHUNKS = json.loads(Path("tests/fixtures/sdk-runtime-events.json").read_text())["complete"]
# Each row asserts the first synthetic preview, terminal category and the only deliverable.
EXPECTED = {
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


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        case = body["messages"][-1]["content"][0]["text"]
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


def check(client, command):
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.calls = Counter()
        server.finished = threading.Event()
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            url = f"http://127.0.0.1:{server.server_port}"
            output = subprocess.check_output([*command, url, *EXPECTED], text=True, timeout=45)
        finally:
            server.finished.set()
            server.shutdown()
            thread.join()
    rows = [json.loads(row) for row in output.splitlines()]
    expected = [[name, *values] for name, values in EXPECTED.items()]
    if rows != expected or server.calls != Counter([*EXPECTED, "retry", "interrupted"]):
        raise AssertionError((client, rows, server.calls))
    print(client, len(rows), "cases,", sum(server.calls.values()), "requests")


if __name__ == "__main__":
    artifacts = [json.loads(line) for line in Path("build.jsonl").read_text().splitlines()]
    binary, = [item["executable"] for item in artifacts
               if item.get("executable") and item["target"]["name"] == "delivery"]
    check("Rust", [binary])
    check("Python", [sys.executable, "delivery.py"])
    check("Node", ["node", "delivery.js"])
