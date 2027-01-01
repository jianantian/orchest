"""Run from the repo root with the stream_asr.rs consumer binary on Linux/OpenSSL."""
import base64
from contextlib import suppress
from dataclasses import dataclass, field
import hashlib
from http.client import parse_headers
import json
import os
from pathlib import Path
import runpy
import socket
import ssl
import subprocess
import sys
import tempfile
from urllib.parse import parse_qs, urlsplit

ws = runpy.run_path("crates/orchest/tests/fixtures/sdk-tts-server.py")
read_frame = ws["read_frame"]
send_frame = ws["send_frame"]


@dataclass(frozen=True)
class Case:
    provider: str
    path: str
    model: str
    wire_model: str
    transcript: str
    duration_ms: int
    options: dict = field(default_factory=dict)


PRIVATE = "Private/A+&?#雪"
CASES = [
    Case("deepgram", "/v1/listen", PRIVATE, PRIVATE, "listen", 500),
    Case("soniox", "/transcribe-websocket", PRIVATE, PRIVATE, "tokens", 350),
    Case("soniox", "/transcribe-websocket", "base", PRIVATE, "override", 350,
         {"model": PRIVATE}),
    Case("elevenlabs", "/v1/speech-to-text/realtime", PRIVATE, PRIVATE, "chunk", 10),
    Case("elevenlabs", "/v1/speech-to-text/realtime", "scribe-v2-realtime",
         "scribe_v2_realtime", "legacy", 10),
]


def serve(stream, case):
    method, target, version = stream.readline().decode().split()
    url = urlsplit(target)
    assert (method, url.path, version) == ("GET", case.path, "HTTP/1.1")
    query = parse_qs(url.query, keep_blank_values=True)
    assert query["tenant"] == ["fixture"]
    headers = parse_headers(stream)
    challenge = headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
    accept = base64.b64encode(hashlib.sha1(challenge.encode()).digest())
    stream.write(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n"
                 b"Connection: Upgrade\r\nSec-WebSocket-Accept: " + accept + b"\r\n\r\n")
    stream.flush()

    if case.provider == "deepgram":
        assert headers["Authorization"] == "Token fixture-key"
        assert query["model"] == [case.wire_model]
        assert read_frame(stream) == bytes(320)
        assert read_frame(stream) == {"type": "CloseStream"}
        replies = [
            {"type": "Results", "is_final": True, "speech_final": True, "start": 0,
             "channel": {"alternatives": [{"transcript": case.transcript, "confidence": 0.9}]}},
            {"type": "Metadata", "duration": 0.5},
        ]
    elif case.provider == "soniox":
        config = read_frame(stream)
        assert config["api_key"] == "fixture-key"
        assert config["model"] == case.wire_model
        assert read_frame(stream) == bytes(320)
        assert read_frame(stream) == b""
        replies = [{"tokens": [{"text": case.transcript, "is_final": True}],
                    "finished": True, "total_audio_proc_ms": 350}]
    elif case.provider == "elevenlabs":
        assert headers["xi-api-key"] == "fixture-key"
        assert query["model_id"] == [case.wire_model]
        for commit, audio in [(False, bytes(320)), (True, b"")]:
            chunk = read_frame(stream)
            assert chunk["message_type"] == "input_audio_chunk"
            assert chunk["commit"] is commit
            assert base64.b64decode(chunk["audio_base_64"], validate=True) == audio
        replies = [{"message_type": "committed_transcript", "text": case.transcript}]
    else:
        raise AssertionError(case.provider)

    for reply in replies:
        send_frame(stream, 1, json.dumps(reply).encode())
    if case.provider != "soniox":
        send_frame(stream, 8, b"\x03\xe8")
        assert read_frame(stream) is None


def run(binary, case, tls, root):
    with socket.create_server(("127.0.0.1", 0)) as server:
        server.settimeout(10)
        url = f"wss://127.0.0.1:{server.getsockname()[1]}{case.path}?tenant=fixture"
        env = dict(os.environ, WSS=url, SSL_CERT_FILE=str(root))
        args = [binary, case.provider, case.model, json.dumps(case.options)]
        with subprocess.Popen(args, env=env, stdout=subprocess.PIPE) as probe:
            try:
                client, _ = server.accept()
                client.settimeout(10)
                with tls.wrap_socket(client, server_side=True) as conn:
                    with conn.makefile("rwb") as stream:
                        serve(stream, case)
                    # Send TLS close_notify so OpenSSL sees clean EOF after the WS close.
                    if case.provider != "soniox":
                        with suppress(ssl.SSLEOFError, ConnectionResetError):
                            conn.unwrap().close()
                output, _ = probe.communicate(timeout=10)
                if probe.returncode:
                    raise subprocess.CalledProcessError(probe.returncode, args)
            finally:
                if probe.poll() is None:
                    probe.kill()

    result = json.loads(output)
    assert result["committed"] == [case.transcript], result
    usage = result["usage"]
    assert usage["provider"] == case.provider, usage
    assert usage["model"] == case.options.get("model", case.model), usage
    assert usage["audio_duration_ms"]["value"] == case.duration_ms, usage
    print(output.decode().strip())


if __name__ == "__main__":
    with ws["fixture_tls"]() as (tls, ca), tempfile.TemporaryDirectory() as directory:
        root = Path(directory) / "ca.pem"
        root.write_text(ca)
        for case in CASES:
            print(f"Testing {case.provider} ({case.transcript})", file=sys.stderr)
            run(sys.argv[1], case, tls, root)
