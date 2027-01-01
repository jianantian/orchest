"""Exercise the installed wheel against local generation endpoints."""

import asyncio
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import threading

import pytest

from orchest import ModelError, generate

MODEL = "Private/Team-A/vNext:2"
VIDEO = "/old/contents/generations/tasks"
QUERY = VIDEO + "/job%2F9%3Fa"


@pytest.fixture
def service():
    calls = []
    polled = threading.Event()
    state = {"status": "succeeded"}

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["content-length"])))
            calls.append(("POST", self.path, body, self.headers.get("authorization")))
            if state["status"] == "rejected":
                self.reply({"request_id": "r42", "error": "secret"}, 400)
            elif self.path == VIDEO:
                self.reply({"id": "job/9?a"})
            elif self.path == "/old/images/generations":
                self.reply({"data": [{"url": "https://a/x.png"}]})
            elif self.path == "/old/v1/music_generation":
                self.reply({"data": {"audio": "https://a/x.mp3"}})
            else:
                self.send_error(404)

        def do_GET(self):
            calls.append(("GET", self.path))
            status = state["status"]
            if status == "queued":
                state["status"] = "succeeded"
            self.reply({
                "status": status,
                "content": {"video_url": "https://a/x.mp4", "last_frame_url": "https://a/end.png"},
            })
            polled.set()

        def reply(self, body, status=200):
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(json.dumps(body).encode())

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever, args=(0.01,))
        thread.start()
        try:
            yield dict(provider="volcengine", model=MODEL, prompt="winter", output="video",
                       api_key="old-key", api_url=f"http://127.0.0.1:{server.server_port}/old/"), calls, state, polled
        finally:
            server.shutdown()
            thread.join()


@pytest.mark.parametrize("output,path,media,file", [
    ("image", "/old/images/generations", "image/png", "x.png"),
    ("video", VIDEO, "video/mp4", "x.mp4"),
    ("music", "/old/v1/music_generation", "audio/mpeg", "x.mp3"),
])
def test_generate(service, output, path, media, file):
    options, calls, _, _ = service
    options.update(output=output, params={"model": "must-not-override"})
    if output == "music":
        options.update(provider="minimax", music={"instrumental": True})
    result = asyncio.run(generate(**options))
    expected = [dict(kind="url", role="primary", media_type=media, url="https://a/" + file)]
    if output == "video":
        expected.append(dict(kind="url", role="preview", media_type="image/png", url="https://a/end.png"))
    assert result["assets"] == expected
    assert calls[0][:2] == ("POST", path)
    assert calls[0][2]["model"] == MODEL
    assert calls[0][3] == "Bearer old-key"
    if output == "music":
        assert calls[0][2]["is_instrumental"] is True
    assert calls[1:] == ([("GET", QUERY)] * 2 if output == "video" else [])


@pytest.mark.parametrize("status,code", [
    ("failed", "provider_task_failed"),
    ("cancelled", "provider_task_failed"),
    ("running", "timeout"),
    ("rejected", "provider_http_error"),
])
def test_generation_errors(service, status, code):
    options, calls, state, _ = service
    state["status"] = status
    with pytest.raises(ModelError) as caught:
        asyncio.run(generate(**options, timeout_ms=500))
    error = caught.value
    assert (error.code, error.provider, error.model) == (code, "volcengine", MODEL)
    assert [call[0] for call in calls] == (["POST"] if status == "rejected" else ["POST", "GET"])
    if status == "rejected":
        assert error.status == 400
        assert error.diagnostic_metadata["request_id"] == "r42"
        assert "secret" not in str(error)


@pytest.mark.parametrize("field,code", [
    ("model", "invalid_request"), ("prompt", "invalid_request"),
    ("output", "invalid_request"), ("provider", "invalid_request"),
    ("api_key", "missing_api_key"),
])
def test_generation_requires_fields(service, field, code):
    options, calls, _, _ = service
    del options[field]
    with pytest.raises(ModelError) as caught:
        asyncio.run(generate(**options))
    assert caught.value.code == code
    assert not calls


def test_queued_video_polls_without_resubmitting(service):
    options, calls, state, _ = service
    state["status"] = "queued"
    result = asyncio.run(generate(**options, timeout_ms=5000))
    assert result["assets"][0]["url"] == "https://a/x.mp4"
    assert [call[:2] for call in calls] == [("POST", VIDEO)] + [("GET", QUERY)] * 3


def test_cancelling_wait_stops_polling(service):
    options, calls, state, polled = service
    state["status"] = "running"

    async def scenario():
        task = asyncio.create_task(generate(**options))
        assert await asyncio.to_thread(polled.wait, 3)
        task.cancel()
        with pytest.raises(asyncio.CancelledError):
            await task
        await asyncio.sleep(1.2)
        assert [call[0] for call in calls] == ["POST", "GET"]

    asyncio.run(scenario())
