"""Local WSS fixture shared by the installed Python and Node SDK tests."""

import base64
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import socket
import ssl
import struct
import subprocess
import tempfile
import threading


def read_frame(stream):
    header = stream.read(2)
    if not header:
        return None
    first, second = header
    size = second & 127
    if size == 126:
        size = struct.unpack("!H", stream.read(2))[0]
    elif size == 127:
        size = struct.unpack("!Q", stream.read(8))[0]
    mask = stream.read(4)
    data = stream.read(size)
    if first & 15 == 8:
        return None
    payload = bytes(byte ^ mask[index % 4] for index, byte in enumerate(data))
    return payload if first & 15 == 2 else json.loads(payload)


def send_frame(stream, opcode, body):
    length = bytes([len(body)]) if len(body) < 126 else b"\x7e" + struct.pack("!H", len(body))
    stream.write(bytes([0x80 | opcode]) + length + body)
    stream.flush()


def send_event(stream, event, **fields):
    body = json.dumps({"event": event, "base_resp": {"status_code": 0}, **fields}).encode()
    send_frame(stream, 1, body)


def serve_volcengine(stream):
    request = read_frame(stream)
    assert request[:4] == bytes([0x11, 0x10, 0x10, 0])
    payload = json.loads(request[8:])
    assert payload["req_params"]["audio_params"]["format"] == "mp3"
    session_id = b"fixture"
    for event, kind, encoding, data in (
        (352, 0xb4, 0, b"ID3fixture"),
        (152, 0x94, 0x10, b"{}"),
    ):
        frame = (
            bytes([0x11, kind, encoding, 0])
            + struct.pack("!iI", event, len(session_id)) + session_id
            + struct.pack("!I", len(data)) + data
        )
        send_frame(stream, 2, frame)


def serve_asr(stream):
    request = read_frame(stream)
    assert request["header"]["action"] == "run-task"
    params = request["payload"]["parameters"]
    assert "orchest_stream" not in params and "ca_cert_pem" not in params

    def emit(event, **payload):
        body = {"header": {"event": event}, "payload": payload}
        send_frame(stream, 1, json.dumps(body).encode())

    emit("task-started")
    audio = read_frame(stream)
    if audio is None:  # explicit cancellation
        return
    assert audio == b"pcm"
    assert read_frame(stream)["header"]["action"] == "finish-task"
    if params.get("stall"):
        assert read_frame(stream) is None
        return
    for sentence in [
        dict(text="draft", sentence_id=1, begin_time=0),
        dict(text="", sentence_id=1, sentence_end=True),
        dict(text="final", sentence_id=2, sentence_end=True, begin_time=25, end_time=80),
        dict(text="final", sentence_id=2, sentence_end=True, begin_time=25, end_time=80),
    ]:
        emit("result-generated", output={"sentence": sentence})
    emit("task-finished")


def serve(stream):
    request_line = stream.readline().decode()
    if not request_line:
        return
    duplex = request_line.startswith("GET /duplex ")
    volcengine = request_line.startswith("GET /volcengine ")
    headers = {}
    while (line := stream.readline().decode()) not in ("", "\r\n"):
        name, value = line.split(":", 1)
        headers[name.lower()] = value.strip()
    asr = request_line.startswith("GET /asr ")
    if asr:
        assert headers["authorization"] == "bearer fixture-key"
    elif volcengine:
        assert headers["x-api-key"] == "fixture-key"
    else:
        assert headers["authorization"] == "Bearer fixture-key"
    accept = base64.b64encode(hashlib.sha1(
        (headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()
    ).digest())
    stream.write(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n"
                 b"Connection: Upgrade\r\nSec-WebSocket-Accept: " + accept + b"\r\n\r\n")
    stream.flush()
    if asr:
        serve_asr(stream)
        return
    if volcengine:
        serve_volcengine(stream)
        return
    send_event(stream, "connected_success")
    while message := read_frame(stream):
        action = message["event"]
        if action == "task_start":
            words = message.get("subtitle_enable", False)
            if words:
                assert message["subtitle_type"] == "word"
                assert "subtitle_enable" not in message["voice_setting"]
                assert "subtitle_type" not in message["voice_setting"]
            send_event(stream, "task_started")
        elif action == "task_continue":
            if message["text"] == "benchmark":
                for index in range(128):
                    send_event(stream, "task_continued", data={"audio": "5a" * 4096}, is_final=index == 127)
                continue
            if message["text"] in ("oversized", "queue-full"):
                status = 2204 if message["text"] == "oversized" else 2205
                send_event(stream, "task_continued", base_resp={"status_code": status, "status_msg": "append rejected"})
                continue
            if message["text"] in ("truncate", "stall"):
                truncating = message["text"] == "truncate"
                send_event(stream, "task_continued", data={"audio": "0061ff"}, is_final=truncating)
                if truncating:
                    assert read_frame(stream)["event"] == "task_finish"
                else:
                    assert read_frame(stream) is None
                return
            if message["text"] == "error":
                send_event(stream, "task_failed", base_resp={"status_code": 1004, "status_msg": "fixture rejected key"})
                return
            if duplex:
                send_event(stream, "sentence_start")
            data = {"audio": "0061ff"}
            if words:
                data["subtitle"] = {"timestamped_words": [
                    {"word": message["text"], "time_begin": 0.25, "time_end": 112}
                ]}
            send_event(stream, "task_continued", data=data, is_final=True,
                       extra_info={"usage_characters": 6, "audio_length": 125})
            if duplex:
                send_event(stream, "sentence_end")
        elif action == "task_flush":
            send_event(stream, "task_flushed")
        elif action == "task_cancel":
            send_event(stream, "task_canceled")
            send_event(stream, "task_continued", data={"audio": "99"}, is_final=False)
        elif action == "task_finish":
            send_event(stream, "task_finished", extra_info={"usage_characters": 6, "audio_length": 125})
            return
        else:
            raise ValueError(f"unknown fixture action {action}")


def handle(client, tls):
    try:
        with client, tls.wrap_socket(client, server_side=True) as secure:
            with secure.makefile("rwb") as stream:
                serve(stream)
    except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
        pass
    finally:
        print("closed", flush=True)


@contextmanager
def fixture_tls():
    with tempfile.TemporaryDirectory() as directory:
        directory = Path(directory)
        root_key, root = directory / "root-key.pem", directory / "root.pem"
        key, cert = directory / "private.pem", directory / "server.pem"
        csr, config = directory / "server.csr", directory / "tls.cnf"
        config.write_text(
            "[req]\nprompt=no\ndistinguished_name=subject\nx509_extensions=root\n"
            "[subject]\nCN=Orchest SDK fixture CA\n"
            "[root]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\n"
            "[server]\nsubjectAltName=DNS:localhost,IP:127.0.0.1\n"
            "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\n"
            "extendedKeyUsage=serverAuth\n"
        )
        commands = [
            ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-sha256", "-days", "1",
             "-keyout", str(root_key), "-out", str(root), "-config", str(config)],
            ["req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=localhost",
             "-keyout", str(key), "-out", str(csr)],
            ["x509", "-req", "-in", str(csr), "-CA", str(root), "-CAkey", str(root_key),
             "-CAcreateserial", "-out", str(cert), "-days", "1", "-sha256",
             "-extfile", str(config), "-extensions", "server"],
        ]
        for command in commands:
            subprocess.run(["openssl", *command], check=True, capture_output=True)
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(cert, key)
        yield tls, root.read_text()


def main():
    with fixture_tls() as (tls, ca):
        with socket.create_server(("127.0.0.1", 0)) as listener:
            port = listener.getsockname()[1]
            print(json.dumps({"endpoint": f"wss://127.0.0.1:{port}", "ca": ca}), flush=True)
            while True:
                client, _ = listener.accept()
                client.settimeout(10)
                threading.Thread(target=handle, args=(client, tls), daemon=True).start()


if __name__ == "__main__":
    main()
