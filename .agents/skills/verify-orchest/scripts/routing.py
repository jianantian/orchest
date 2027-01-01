"""Offline, installed-artifact check. Only the loopback service supplies wire evidence."""
import base64
from collections import Counter
from contextlib import contextmanager
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import runpy
import select
import shutil
import socket
import tarfile
import zipfile
import struct
import threading

PHASES = ("A", "B", "rollback")
VIDEO = "/contents/generations/tasks"
POST = {"/v1/chat/completions": "chat", "/asr": "asr", "/images/generations": "image",
        "/v1/music_generation": "music", VIDEO: "video"}
MEDIA = {"music": ("mp3", "audio/mpeg"), "image": ("png", "image/png"), "video": ("mp4", "video/mp4")}
ROUTES = {"chat": "openai/chat", "asr": "aliyun/batch", "music": "minimax/music",
          "video": "volcengine/video", "image": "volcengine/image", "tts": "volcengine/tts",
          "streaming": "aliyun/streaming"}


def check(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def slot(phase):
    return "B" if phase == "B" else "A"


def asset(phase, kind):
    return f"https://assets.invalid/{phase}.{MEDIA[kind][0]}"


@contextmanager
def service(root, wire):
    """A's first poll and speech completion wait until B reaches its own video job."""
    frames = runpy.run_path(str(root / "crates/orchest/tests/fixtures/sdk-tts-server.py"))
    first_poll, switched = threading.Event(), threading.Event()
    errors = []
    calls = []
    counts = Counter()

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def record(self, phase, kind, **fields):
            event = dict(method=self.command, path=self.path, phase=phase, operation=kind, **fields)
            calls.append(event)
            with wire.open("a") as log:
                print(json.dumps(event), file=log)

        def handle_one_request(self):
            try:
                super().handle_one_request()
            except Exception as exc:
                errors.append(str(exc))
                self.close_connection = True
                self.send_error(400)

        def reply(self, body):
            data = body.encode() if isinstance(body, str) else json.dumps(body).encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream" if isinstance(body, str) else "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_POST(self):
            _, target, path = self.path.split("/", 2)
            kind = POST["/" + path]
            phase = PHASES[counts[kind]]
            counts[kind] += 1
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            model = body["model"]
            self.record(phase, kind, model=model)
            check(self.headers["Authorization"] == "Bearer fixture-key", "wrong auth")
            check(target == slot(phase) and model == f"Private/{target}/vNext:7", "wrong deployment or model")
            if kind == "chat":
                check(body["stream"] and body["messages"][-1]["content"] == phase, "wrong chat request")
                chunk = {"choices": [{"delta": {"content": phase}, "finish_reason": "stop"}],
                         "usage": {"prompt_tokens": 7, "completion_tokens": 2}}
                self.reply("data: " + json.dumps(chunk) + "\n\ndata: [DONE]\n\n")
            elif kind == "asr":
                audio = body["input"]["messages"][-1]["content"][0]["input_audio"]["data"]
                check(audio == "data:audio/mpeg;base64,cGNt", "wrong ASR audio")
                self.reply({"output": {"text": phase}, "usage": {"duration": 2}})
            elif kind == "image":
                self.reply({"data": [{"url": asset(phase, kind)}]})
            elif kind == "music":
                check(body["is_instrumental"], "wrong music options")
                self.reply({"data": {"audio": asset(phase, kind)}})
            else:
                self.reply({"id": "job-" + phase})

        def do_GET(self):
            if self.headers.get("Upgrade", "").lower() == "websocket":
                self.speech()
                return
            phase = self.path.rsplit("job-", 1)[-1]
            self.record(phase, "query")
            check(phase in PHASES and self.path == f"/{slot(phase)}{VIDEO}/job-{phase}", "unexpected GET")
            check(self.headers["Authorization"] == "Bearer fixture-key", "wrong video auth")
            if phase == "A":
                first_poll.set()
                check(switched.wait(12), "A video did not overlap B")
            elif phase == "B":
                switched.set()
            self.reply({"status": "succeeded", "content": {"video_url": asset(phase, "video")}})

        def speech(self):
            accept = hashlib.sha1((self.headers["Sec-WebSocket-Key"] +
                                   "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()
            self.protocol_version = "HTTP/1.1"
            self.send_response(101)
            self.send_header("Upgrade", "websocket")
            self.send_header("Connection", "Upgrade")
            self.send_header("Sec-WebSocket-Accept", base64.b64encode(accept).decode())
            self.end_headers()
            self.close_connection = True
            if self.path.startswith("/omni/"):
                self.realtime()
                return
            if self.path.startswith("/asr/"):
                self.transcribe()
                return
            phase = PHASES[counts["tts"]]
            counts["tts"] += 1
            target = slot(phase)
            check(self.path == "/" + target and self.headers["X-Api-Key"] == "fixture-key", "wrong speech route")
            frame = frames["read_frame"](self.rfile)
            resource = self.headers["X-Api-Resource-Id"]
            params = json.loads(frame[8:])["req_params"]
            self.record(phase, "tts", resource=resource, speaker=params["speaker"], header=frame[:4].hex())
            check(frame[:4].hex() == "11101000" and resource == "resource-" + target, "wrong protocol or resource")
            check(params["speaker"] == "speaker-" + target and params["text"] == phase, "wrong speech input")
            if phase == "A":
                check(first_poll.wait(10), "A video was not submitted")
            for code, kind, codec, data in [(352, 0xb4, 0, ("ID3" + phase).encode()),
                                             (152, 0x94, 0x10, b'{"usage":{"text_words":6}}')]:
                if phase == "A" and code == 152:
                    check(switched.wait(12), "A speech did not overlap B")
                payload = struct.pack("!iI", code, 1) + target.encode() + struct.pack("!I", len(data)) + data
                frames["send_frame"](self.wfile, 2, bytes([0x11, kind, codec, 0]) + payload)

        def realtime(self):
            phase = PHASES[counts["realtime"]]
            counts["realtime"] += 1
            target = slot(phase)
            check(self.path == "/omni/" + target and self.headers["X-Api-App-ID"] == target
                  and self.headers["X-Api-Access-Key"] == "key-" + target
                  and self.headers["X-Api-Resource-Id"] == "resource-" + target, "wrong realtime deployment")

            def receive(code):
                frame = frames["read_frame"](self.rfile)
                check(frame[4:8] == struct.pack("!i", code), "wrong realtime event")
                return frame[8:]

            def emit(code, session, data=b"{}"):
                header = b"\x11\xb4\x00\x00" if code == 352 else b"\x11\x94\x10\x00"
                body = struct.pack("!iI", code, len(session)) + session + struct.pack("!I", len(data)) + data
                frames["send_frame"](self.wfile, 2, header + body)

            receive(1)
            emit(50, b"")
            frame = receive(100)
            size = int.from_bytes(frame[:4], "big")
            session = frame[4:4 + size]
            params = json.loads(frame[8 + size:])
            model = params["dialog"]["extra"]["model"]
            check(model == f"Private/{target}/vNext:7" and params["tts"]["speaker"] == "speaker-" + target,
                  "wrong realtime model or speaker")
            self.record(phase, "realtime", model=model)
            emit(150, session)
            for _ in range(2 if phase == "B" else 1):
                frame = receive(200)
                check(frame[4:4 + size] == session and frame[8 + size:] == phase.encode(), "wrong audio")
                emit(352, session, phase.encode())
            check(receive(102)[4:4 + size] == session, "wrong session closed")
            receive(2)
            emit(152, session)

        def transcribe(self):
            phase = PHASES[counts["streaming"]]
            counts["streaming"] += 1
            target = slot(phase)
            check(self.path == "/asr/" + target and self.headers["Authorization"] == "bearer fixture-key",
                  "wrong ASR route")
            task = frames["read_frame"](self.rfile)
            model = task["payload"]["model"]
            self.record(phase, "streaming", model=model)
            check(task["header"]["action"] == "run-task" and model == f"Private/{target}/vNext:7",
                  "wrong run-task")
            check("ca_cert_pem" not in json.dumps(task), "TLS configuration leaked into run-task")

            def emit(event, payload=None):
                data = {"header": {"event": event, "task_id": task["header"]["task_id"]}, "payload": payload}
                frames["send_frame"](self.wfile, 1, json.dumps(data).encode())

            emit("task-started")
            check(frames["read_frame"](self.rfile) == bytes(320), "missing ASR audio")
            finish = frames["read_frame"](self.rfile)["header"]
            check(finish["action"] == "finish-task" and finish["task_id"] == task["header"]["task_id"],
                  "wrong finish-task")
            emit("result-generated", {"output": {"sentence": {"text": phase, "sentence_end": True}},
                                      "usage": {"duration": 2}})
            emit("task-finished")

    with socket.create_server(("127.0.0.1", 0)) as fixed, frames["fixture_tls"]() as (tls, ca), \
            ThreadingHTTPServer(("127.0.0.1", 0), Handler) as http, \
            ThreadingHTTPServer(("127.0.0.1", 0), Handler) as ws:
        ws.socket = tls.wrap_socket(ws.socket, server_side=True)
        threads = [threading.Thread(target=s.serve_forever, args=(0.02,)) for s in (http, ws)]
        for thread in threads:
            thread.start()
        try:
            yield {"HTTP": f"http://127.0.0.1:{http.server_port}", "WSS": f"wss://127.0.0.1:{ws.server_port}",
                   "CA": ca, "FIXED": f"wss://127.0.0.1:{fixed.getsockname()[1]}/fixed"}, calls
            check(not select.select([fixed], [], [], 0)[0], "fixed ASR opened a connection")
        finally:
            http.shutdown()
            ws.shutdown()
            for thread in threads:
                thread.join()
            check(not errors, f"fixture rejected requests: {errors}")


def validate(records, calls, *, realtime=False):
    expected = Counter((p, op) for p in PHASES for op in ROUTES)
    if realtime:
        expected.update((p, "realtime") for p in PHASES)
    check(Counter((r["phase"], r["operation"]) for r in records) == expected, "missing or duplicate result")
    expected.update((p, "query") for p in PHASES for _ in range(2))
    check(Counter((r["phase"], r["operation"]) for r in calls) == expected, "wrong request counts")
    for row in records:
        phase, op = row["phase"], row["operation"]
        if op in MEDIA:
            check(row["assets"] == [dict(kind="url", role="primary", media_type=MEDIA[op][1],
                                         url=asset(phase, op))], "wrong asset")
        elif op == "tts":
            usage = row["usage"]
            check(usage["model"] == "resource-" + slot(phase) and usage["outcome"] == "completed"
                  and usage["billed_characters"] == 6 and usage.get("cost_estimate") is None, "wrong TTS usage")
        else:
            check(row["text"] == phase, "wrong text")
            if op in ("asr", "streaming") and "usage" in row:
                usage = row["usage"]
                check(usage["model"] == f"Private/{slot(phase)}/vNext:7" and usage["outcome"] == "completed"
                      and usage["audio_duration_ms"] == {"source": "provider_reported", "value": 2000}
                      and usage.get("cost_estimate") is None, "wrong ASR usage")
            if op == "chat":
                usage = row["usage"]
                check((usage["input_tokens"], usage["output_tokens"], usage.get("cost_usd")) == (7, 2, None),
                      "wrong chat usage")
    routes = {**ROUTES, "realtime": "volcengine/realtime", "query": ROUTES["video"]}
    return dict(Counter(routes[r["operation"]] for r in calls))


def verify_identity(run, name, identity, packages, manifest):
    version = packages["version"]
    if name == "python":
        # Maturin encodes a SemVer -rc.N suffix as rcN in wheel metadata.
        version = version.replace("-rc.", "rc")
    check(identity["version"] == version, "wrong SDK version")
    paths = [Path(identity["path"])]
    if name != "rust":
        paths.append(Path(identity["native"]))
    if name == "node":
        check(identity["nativeVersion"] == version, "wrong platform version")
    result = {}
    for path in paths:
        check(path.resolve().is_relative_to(run), "artifact loaded outside run")
        relative = str(path.resolve().relative_to(run))
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        check(manifest["artifacts"].get(relative) == digest, "unrecognized artifact path or hash")
        result[str(path)] = digest
    return result


def drive(root, run, work, env, execute, write):
    scratch = run / "scratch"
    packages = json.loads((run / "packages.json").read_text())
    manifest = json.loads((run / "manifest.json").read_text())
    verify_archives(run, packages, manifest)
    proof = {}
    commands = {"rust": [str(scratch / "bin/routing")],
                "python": [str(scratch / "venv/bin/python"), "-I", str(scratch / "routing.py")],
                "node": ["node", str(scratch / "typescript/routing.cjs")]}
    for name, command in commands.items():
        prefix = run / ("routing-" + name)
        with service(root, run / f"routing-{name}.requests.jsonl") as (settings, calls):
            output = execute(command, work, prefix, 60, {**env, **settings})
        lines = [json.loads(line) for line in output.splitlines() if line]
        identity = lines.pop(0)["identity"]
        check(lines.pop(0) == {"fixed_asr": "invalid_request"}, "fixed ASR was not rejected")
        installed = verify_identity(run, name, identity, packages, manifest)
        check(identity["pid"] == json.loads(prefix.with_suffix(".exit.json").read_text())["pid"], "PID mismatch")
        proof[name] = dict(identity=identity, loaded_sha256=installed, requests=validate(lines, calls, realtime=name == "rust"))
    stale = negative_control(run, work, env, execute, packages, manifest, proof["python"]["identity"])
    verify_archives(run, packages, manifest)
    return dict(stale_package=stale, fixed_asr="invalid_request before connect",
                revision=manifest["revision"], source_sha256=manifest["source_sha256"], packages=packages,
                consumers=proof, scope="loopback only, no model list endpoint")


def verify_archives(run, packages, manifest):
    """Compare installed code to its archive, independently of the installed file list."""
    scratch = run / "scratch"
    wheel = scratch / "wheels" / packages["wheel"]
    installed, = (scratch / "venv/lib").glob("python*/site-packages/orchest")
    with zipfile.ZipFile(wheel) as archive:
        for member in archive.namelist():
            if (member.startswith("orchest/") and member.endswith((".so", ".py"))) or (
                    member.startswith("orchest_py.libs/") and not member.endswith("/")):
                check((installed.parent / member).read_bytes() == archive.read(member),
                      f"wheel differs from installation: {member}")
    for package in packages["npm_archives"]:
        with tarfile.open(scratch / "packages" / package["name"]) as archive:
            meta = json.load(archive.extractfile("package/package.json"))
            check(meta["version"] == packages["version"], "wrong npm version")
            target = scratch / "typescript/node_modules" / meta["name"]
            for member in archive:
                if member.name.endswith((".node", ".js", "package.json")):
                    path = target / Path(member.name).relative_to("package")
                    check(path.read_bytes() == archive.extractfile(member).read(),
                          f"npm archive differs from installation: {member.name}")
    check(manifest["artifacts"]["scratch/bin/routing"] ==
          hashlib.sha256((scratch / "bin/routing").read_bytes()).hexdigest(), "wrong Rust executable")


def negative_control(run, work, env, execute, packages, manifest, identity):
    """Import a second copy with deliberately stale distribution metadata."""
    shadow = work / "shadow"
    package = Path(identity["path"]).parent
    shutil.copytree(package, shadow / "orchest")
    # Repaired Linux wheels resolve bundled libraries relative to the extension.
    libraries = package.parent / "orchest_py.libs"
    if libraries.is_dir():
        shutil.copytree(libraries, shadow / libraries.name)
    metadata = shadow / "orchest_py-0.0.0.dist-info"
    metadata.mkdir()
    (metadata / "METADATA").write_text("Name: orchest-py\nVersion: 0.0.0\n")
    program = """
import sys, json, importlib.metadata
sys.path.insert(0, sys.argv[1])
import orchest
print(json.dumps(dict(path=orchest.__file__, native=orchest.orchest_py.__file__,
                      version=importlib.metadata.version("orchest-py"))))
"""
    wrong = json.loads(execute([str(run / "scratch/venv/bin/python"), "-I", "-c", program, str(shadow)],
                               work, run / "routing-shadow", 30, env))
    check(wrong["version"] == "0.0.0" and Path(wrong["native"]).is_relative_to(shadow), "wrong control setup")
    for obj in (wrong, {**wrong, "version": identity["version"]}):
        try:
            verify_identity(run, "python", obj, packages, manifest)
        except RuntimeError:
            continue
        raise RuntimeError("stale or unpinned Python installation accepted")
    return {"rejected": True, "identity": wrong, "same_version_wrong_path_rejected": True}
