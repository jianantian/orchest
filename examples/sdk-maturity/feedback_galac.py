"""Optional integration test with a trusted, isolated galac checkout and its paired desktop fixture."""
from contextlib import closing, ExitStack, nullcontext
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import secrets
import sqlite3
import subprocess
import sys
import threading
import time
import tomllib

HERE = Path(__file__).resolve().parent
PYTHON = [sys.executable, "-B", "-S"]


def model(stack, root):
    release = threading.Event()
    token = secrets.token_hex(16)
    key = root / "model-key"
    key.write_text(token)

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_POST(self):
            assert self.headers.get("x-api-key") == token
            self.rfile.read(int(self.headers["Content-Length"]))
            self.server.calls += 1
            if self.server.mode == "failed":
                self.send_error(400)
                return
            if self.server.mode == "slow":
                assert release.wait(45)
            frames = [
                dict(type="message_start", message=dict(usage=dict(input_tokens=1))),
                dict(type="content_block_start", content_block=dict(type="text")),
                dict(type="content_block_delta", delta=dict(type="text_delta", text="private-reply")),
                dict(type="content_block_stop"),
                dict(type="message_delta", delta=dict(stop_reason="end_turn"), usage=dict(output_tokens=1)),
                dict(type="message_stop"),
            ]
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            for frame in frames:
                self.wfile.write(f"event: {frame['type']}\ndata: {json.dumps(frame)}\n\n".encode())

    server = stack.enter_context(HTTPServer(("127.0.0.1", 0), Handler))
    server.calls, server.mode = 0, "ok"
    threading.Thread(target=server.serve_forever, daemon=True).start()
    stack.callback(server.shutdown)
    stack.callback(release.set)
    with (root / "self-hosted.env").open("a") as config:
        print("\nGALAC_MODEL_PROTOCOL=messages", f"GALAC_MODEL_KEY_FILE={key}",
              f"GALAC_MODEL_API_ROOT=http://127.0.0.1:{server.server_port}/v1",
              "GALAC_MODEL_ID=fixture", file=config, sep="\n")
    return server, release, token


def verify(root, _platform, _stage, binary, _fault, primary, _secondary):
    from mobile_pairing import start_service, wait_for
    with ExitStack() as stack:
        _, _, _, api, restart = start_service(stack, root, binary, *primary)
        server, release, token = model(stack, root)
        restart()
        project, other = [api("/api/projects", dict(name=name), "POST")["project_id"]
                          for name in ("Private", "Other")]

        def query(sql):
            return subprocess.check_output(["psql", "-XAtqw", "-h", root, "-U", "galac", "-d", "galac",
                                            "-v", "ON_ERROR_STOP=1", "-c", sql], text=True).strip()

        account = query("SELECT DISTINCT account_id FROM projects")
        subprocess.run(["createuser", "-h", root, "-U", "tester", "observer"], check=True)
        query("""
            GRANT SELECT(account_id,project_id) ON projects TO observer;
            GRANT SELECT(account_id,project_id,message_id,in_reply_to,sender,recipient,kind,created_at)
                ON collaboration_messages TO observer;
            GRANT SELECT(account_id,project_id,run_id,record) ON agent_runs TO observer;
            GRANT SELECT(account_id,input_id,run_id,record) ON agent_run_inputs TO observer""")
        work = root / "relay"
        relay = [*PYTHON, HERE / "feedback_relay.py"]
        clean = dict(PATH=os.environ["PATH"])
        until = str(int(time.time()) + 240)
        period = "5"  # Give both maintenance workers time to observe the same complete window.
        peak = 0

        def send(target, wait=True):
            path = f"/api/projects/{target}/conversation"
            message = api(path, dict(body="private-input"), "POST")
            if wait:
                def replies():
                    return [m["body"] for m in api(path)["messages"]
                            if m.get("in_reply_to") == message["message_id"]]
                return wait_for(replies, bool)

        def worker(command, env=clean):
            process = stack.enter_context(subprocess.Popen(command, env=env, stdout=subprocess.DEVNULL))
            stack.callback(process.terminate)
            return process

        def report():
            nonlocal peak
            raw = (work / "report.json").read_text()
            size = 0
            for file in work.rglob("*"):
                try:
                    if file.is_file():
                        size += file.stat().st_size
                except FileNotFoundError:
                    pass
            peak = max(peak, size)
            assert not any(v in raw for v in (account, project, other, str(root), token, "private-", "fixture"))
            return json.loads(raw)

        def observe(check):
            return wait_for(report, lambda r: check(r, r.get("totals", {})))

        baseline = send(project)  # Outside the grant.
        assert baseline == ["private-reply"] and server.calls == 1
        grant = json.loads(subprocess.check_output([
            *relay, "init", work, "--product", "galac", "--basis", "receipts", "--samples", "synthetic",
            "--environment", "test", "--period", period, "--slots", "120", "--history", "180",
            "--until", until, "--sdk", sdk["version"], "--host", host_version, "--policy", "1"], env=clean))
        receive = [*relay, "receive", work, "--daily", "--poll", "1"]
        receiver = worker(receive)
        wait_for(lambda: (work / "report.json").exists(), bool)
        observe(lambda r, _: r["missing"] > 0)
        assert time.time() >= grant["since"]
        reader_env = dict(clean, PGHOST=str(root), PGUSER="observer", RECEIPT_ACCOUNT=account,
                          RECEIPT_PROJECT=project)
        produce = [*PYTHON, "scripts/coordinator_feedback.py", work / "source", "--period", period,
                   "--slots", "120", "--until", until, "--samples", "synthetic", "--sdk", sdk["version"]]
        producer = worker([*produce, "--poll", "1"], reader_env)
        sender = worker([*relay, "send", work, "--poll", "1"])
        send(other)
        send(project)
        observe(lambda r, t: t.get("replied") == 1 and r["idle"] > 0)
        server.mode = "slow"
        send(project, wait=False)
        observe(lambda r, t: t.get("running") == 1 and t.get("delivered") == 2)
        release.set()
        observe(lambda r, t: t.get("replied") == 2 and r["revised"] > 0)
        receiver.terminate()
        receiver.wait(5)
        restart()
        server.mode = "ok"
        assert send(other) == baseline and server.calls == 5  # Still answers while the receiver is down.
        server.mode = "failed"
        send(project, wait=False)
        wait_for(lambda: server.calls, lambda calls: calls >= 6)
        # The receiver is down. Wait for the sender's durable queue, not an arbitrary sleep.

        def queued_failure():
            with closing(sqlite3.connect((work / "queue.sqlite").as_uri() + "?mode=ro", uri=True)) as db:
                return any(json.loads(raw)["window"]["failed"] for raw, in db.execute(
                    "SELECT packet FROM windows WHERE pending=1"))

        wait_for(queued_failure, bool)
        assert report()["totals"]["requests"] == 2
        receiver = worker(receive)
        r = observe(lambda r, t: t.get("failed") == 1 and r["missing"] == 0)
        for key, expected in dict(requests=3, registered=3, delivered=3, completed=2,
                                  replied=2, failed=1, running=0).items():
            assert r["totals"][key] == expected, key
        assert r["conflicts"] == r["dropped"] == 0 and server.calls == 6
        digest = json.loads((work / "daily.json").read_text())
        days = digest["days"]
        assert sum(day["valid"] for day in days) == r["valid"]
        assert sum(day["totals"].get("requests", 0) for day in days) == 3
        assert sum(day["totals"].get("replied", 0) for day in days) == 2
        assert sum(day["totals"].get("failed", 0) for day in days) == 1
        assert sum(day["revised"] for day in days) >= 1
        assert "登记" in (work / "daily.md").read_text(encoding="utf-8")
        print(json.dumps(digest, sort_keys=True), flush=True)
        # Time a read-only query separately from the request path. Never start a second writer.
        import coordinator_feedback
        from unittest.mock import patch
        times = []
        with patch.dict(os.environ, reader_env, clear=True):
            for _ in range(20):
                start = time.monotonic()
                rows = coordinator_feedback.query(r["since"], r["through"], int(period))
                times.append(1000 * (time.monotonic() - start))
                assert sum(row["requests"] for row in rows) == 3
        times.sort()
        print("psql ms median/p95", round((times[9] + times[10]) / 2, 2), round(times[18], 2))
        files = [f for f in work.rglob("*") if f.is_file()]
        for f in files:
            assert not f.stat().st_mode & 0o077
            data = f.read_bytes()
            assert not any(v.encode() in data for v in (account, project, other, token, "private-", str(root)))
        print("sampled peak bytes", peak)
        stop = time.monotonic()
        (work / "source/enabled").unlink()
        for proc in (sender, receiver, producer):
            assert proc.wait(10) == 0
        assert report() == {"status": "disabled"}
        assert not list(work.glob("*.sqlite*")) and not list((work / "source").iterdir())
        assert not list(work.glob("daily.*"))
        print("stop seconds", round(time.monotonic() - stop, 3))
        print("PASS paired galac service, scoped receipts, late reply, outage, restart, withdrawal")


if __name__ == "__main__":
    if len(sys.argv) != 2 or not __debug__:
        raise SystemExit("pass a trusted galac fixture checkout, with Python 3.11+ assertions enabled")
    os.chdir(sys.argv[1])
    lock = tomllib.loads(Path("Cargo.lock").read_text())
    host_version, = [p["version"] for p in lock["package"] if p["name"] == "galac-server"]
    sdk, = [p for p in lock["package"] if p["name"] == "orchest"]
    assert sdk["version"] in ("0.9.0", "0.10.0", "0.11.0") and sdk["source"] == "registry+https://github.com/rust-lang/crates.io-index"
    sys.path.insert(0, str(Path("scripts").resolve()))
    sys.path.insert(0, str(Path("scripts/tests").resolve()))
    from mobile_pairing import rehearse
    rehearse("desktop", lambda _: nullcontext(), verify)
