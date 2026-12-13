"""Linux/OpenSSL supplementary positive test for the fixed ASR service."""
import base64
import gzip
import hashlib
import json
import os
from pathlib import Path
import runpy
import socket
import struct
import subprocess
import sys
import tempfile

ws = runpy.run_path("crates/orchest/tests/fixtures/sdk-tts-server.py")


def serve(stream):
    assert stream.readline().startswith(b"GET /asr ")
    headers = {}
    while (line := stream.readline()) not in (b"", b"\r\n"):
        key, value = line.decode().split(":", 1)
        headers[key.lower()] = value.strip()
    assert headers["x-api-resource-id"] == "private-resource"
    assert headers["x-api-key"] == "fixture-key"
    challenge = headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
    accept = base64.b64encode(hashlib.sha1(challenge.encode()).digest())
    stream.write(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n"
                 b"Connection: Upgrade\r\nSec-WebSocket-Accept: " + accept + b"\r\n\r\n")
    stream.flush()
    first = ws["read_frame"](stream)
    assert json.loads(gzip.decompress(first[8:]))["request"]["model_name"] == "bigmodel"
    assert ws["read_frame"](stream)[8:] == bytes(320)
    assert ws["read_frame"](stream)[1] == 0x22
    body = json.dumps({"result": {"text": "fixture"}, "audio_info": {"duration": 500}}).encode()
    ws["send_frame"](stream, 2, bytes.fromhex("11921000") + struct.pack("!I", len(body)) + body)


if __name__ == "__main__":
    with ws["fixture_tls"]() as (tls, ca), tempfile.TemporaryDirectory() as directory, \
            socket.create_server(("127.0.0.1", 0)) as server:
        root = Path(directory) / "ca.pem"
        root.write_text(ca)
        server.settimeout(10)
        env = dict(os.environ, WSS=f"wss://127.0.0.1:{server.getsockname()[1]}/asr", SSL_CERT_FILE=str(root))
        with subprocess.Popen([sys.argv[1]], env=env) as probe:
            try:
                client, _ = server.accept()
                client.settimeout(10)
                with tls.wrap_socket(client, server_side=True) as connection, connection.makefile("rwb") as stream:
                    serve(stream)
                sys.exit(probe.wait(timeout=10))
            finally:
                if probe.poll() is None:
                    probe.kill()
