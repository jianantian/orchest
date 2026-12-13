"""One loopback exchange per process. Fail on unexpected requests or frames."""

import base64
from email.parser import BytesParser
from email.policy import default
import hashlib
from http.server import BaseHTTPRequestHandler
import json
from pathlib import Path
import runpy
import socket
import sys

sdk = runpy.run_path(str(Path(__file__).resolve().parents[3] / "orchest/tests/fixtures/sdk-tts-server.py"))
read_frame = sdk["read_frame"]
send_frame = sdk["send_frame"]
send_event = sdk["send_event"]


class Request(BaseHTTPRequestHandler):
    # Parse exactly one request. Protocol checks run below, outside the handler.
    def handle(self):
        self.raw_requestline = self.rfile.readline()
        assert self.parse_request()
        self.body = self.rfile.read(int(self.headers.get("Content-Length", 0)))

    def log_message(self, *args):
        pass


def batch(listener, provider, model):
    upload = "http://127.0.0.1/uploaded"
    jobs = {
        "assemblyai": [
            ("POST", "/upload", {"upload_url": upload}),
            ("POST", "/transcript", {"id": "abc"}),
            ("GET", "/transcript/abc", {"status": "completed", "text": "first", "audio_duration": 1.25}),
        ],
        "speechmatics": [
            ("POST", "/jobs", {"id": "xyz"}),
            ("GET", "/jobs/xyz", {"job": {"status": "done"}}),
            ("GET", "/jobs/xyz/transcript?format=json-v2", {
                "job": {"duration": 2.5},
                "results": [{"type": "word", "alternatives": [{"content": "second"}]}],
            }),
        ],
    }
    for method, path, response in jobs[provider]:
        client, address = listener.accept()
        with client:
            client.settimeout(10)
            request = Request(client, address, None)
            assert (request.command, request.path) == (method, "/" + provider + path)
            auth = "fixture-key" if provider == "assemblyai" else "Bearer fixture-key"
            assert request.headers["Authorization"] == auth
            if path == "/upload":
                assert request.body == b"sample"
            elif path == "/transcript":
                body = json.loads(request.body)
                assert body["audio_url"] == upload
                assert body["speech_model"] == model, body
            elif path == "/jobs":
                header = f"Content-Type: {request.headers['Content-Type']}\r\n\r\n"
                mime = BytesParser(policy=default).parsebytes(header.encode() + request.body)
                parts = {p.get_param("name", header="content-disposition"): p.get_payload(decode=True)
                         for p in mime.iter_parts()}
                assert parts["data_file"] == b"sample"
                config = json.loads(parts["config"])
                assert config["type"] == "transcription"
                assert config["transcription_config"]["operating_point"] == model, config
            client.sendall(b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n" + json.dumps(response).encode())


def aliyun(stream, model):
    start = read_frame(stream)
    assert start["header"]["action"] == "run-task"
    task = start["header"]["task_id"]
    payload = start["payload"]
    assert payload["task"] == "tts"
    assert payload["model"] == model, payload
    assert payload["parameters"]["voice"] == "speaker"
    assert payload["parameters"]["format"] == "mp3"
    send_frame(stream, 1, json.dumps({"header": {"event": "task-started", "task_id": task}}).encode())
    append = read_frame(stream)
    assert append["header"]["action"] == "continue-task"
    assert append["header"]["task_id"] == task
    assert append["payload"]["input"]["text"] == "hello"
    send_frame(stream, 2, b"aliyun-audio")
    finish = read_frame(stream)
    assert finish["header"]["action"] == "finish-task"
    assert finish["header"]["task_id"] == task
    send_frame(stream, 1, json.dumps({
        "header": {"event": "task-finished", "task_id": task},
        "payload": {"usage": {"characters": 7}},
    }).encode())


def minimax(stream, model, duplex):
    send_event(stream, "connected_success")
    start = read_frame(stream)
    assert start["event"] == "task_start"
    assert start["model"] == model, start
    assert start["voice_setting"]["voice_id"] == "speaker"
    assert start["audio_setting"]["format"] == "mp3"
    if duplex:
        assert start["session_id"]
    send_event(stream, "task_started")
    append = read_frame(stream)
    assert append["event"] == "task_continue"
    assert append["text"] == "hello"
    if duplex:
        send_event(stream, "sentence_start")
    send_event(stream, "task_continued", data={"audio": "0061ff"}, is_final=True,
               extra_info={"usage_characters": 8})
    if duplex:
        send_event(stream, "sentence_end")
    assert read_frame(stream)["event"] == "task_finish"
    send_event(stream, "task_finished", extra_info={"usage_characters": 8})


def synthesis(listener, tls, provider, operation, model):
    client, address = listener.accept()
    client.settimeout(10)
    with client, tls.wrap_socket(client, server_side=True) as secure:
        request = Request(secure, address, None)
        assert request.command == "GET"
        assert request.path == f"/{provider}/{operation}"
        assert request.headers["Authorization"].lower() == "bearer fixture-key"
        key = request.headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
        accept = base64.b64encode(hashlib.sha1(key.encode()).digest())
        secure.sendall(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n"
                       b"Connection: Upgrade\r\nSec-WebSocket-Accept: " + accept + b"\r\n\r\n")
        with secure.makefile("rwb") as stream:
            if provider == "aliyun":
                aliyun(stream, model)
            else:
                minimax(stream, model, operation == "duplex")


if __name__ == "__main__":
    provider, operation, model = sys.argv[1:]
    with socket.create_server(("127.0.0.1", 0)) as listener:
        listener.settimeout(15)
        port = listener.getsockname()[1]
        if operation == "batch":
            print(json.dumps({"url": f"http://127.0.0.1:{port}"}), flush=True)
            batch(listener, provider, model)
        else:
            with sdk["fixture_tls"]() as (tls, ca):
                print(json.dumps({"url": f"wss://127.0.0.1:{port}", "ca": ca}), flush=True)
                synthesis(listener, tls, provider, operation, model)
