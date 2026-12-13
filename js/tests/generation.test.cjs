"use strict";

const assert = require("node:assert/strict");
const http = require("node:http");
const { test } = require("node:test");
const { generate, ProviderError } = require("../index.js");

const model = "Private/Team-A/vNext:2";
const video = "/old/contents/generations/tasks";
const query = video + "/job%2F9%3Fa";

async function fixture(t, status = "succeeded") {
  const calls = [];
  let onPoll;
  const polled = new Promise(resolve => { onPoll = resolve; });
  const server = http.createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = chunks.length ? JSON.parse(Buffer.concat(chunks)) : null;
    calls.push({ method: req.method, path: req.url, body, auth: req.headers.authorization });
    res.setHeader("content-type", "application/json");
    if (status === "rejected") {
      res.statusCode = 400;
      res.end(JSON.stringify({ error: "secret", request_id: "r42" }));
    } else if (req.url === video) {
      res.end(JSON.stringify({ id: "job/9?a" }));
    } else if (req.url === query) {
      res.end(JSON.stringify({ status, content: {
        video_url: "https://a/x.mp4", last_frame_url: "https://a/end.png",
      } }));
      if (status === "queued") status = "succeeded";
      onPoll();
    } else if (req.url === "/old/images/generations") {
      res.end(JSON.stringify({ data: [{ url: "https://a/x.png" }] }));
    } else if (req.url === "/old/v1/music_generation") {
      res.end(JSON.stringify({ data: { audio: "https://a/x.mp3" } }));
    } else {
      res.writeHead(404).end();
    }
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  t.after(() => new Promise(resolve => server.close(resolve)));
  const options = {
    provider: "volcengine", model, output: "video", prompt: "winter",
    apiKey: "old-key", apiUrl: `http://127.0.0.1:${server.address().port}/old/`,
  };
  return { options, calls, polled };
}

for (const [output, path, media, file] of [
  ["image", "/old/images/generations", "image/png", "x.png"],
  ["video", video, "video/mp4", "x.mp4"],
  ["music", "/old/v1/music_generation", "audio/mpeg", "x.mp3"],
]) {
  test(`generate ${output} submits once`, async t => {
    const { options, calls } = await fixture(t);
    if (output === "music") {
      options.provider = "minimax";
      options.music = { instrumental: true };
    }
    const result = await generate({ ...options, output, params: { model: "must-not-override" } });
    const expected = [{ kind: "url", role: "primary", media_type: media, url: "https://a/" + file }];
    if (output === "video") {
      expected.push({ kind: "url", role: "preview", media_type: "image/png", url: "https://a/end.png" });
    }
    assert.deepEqual(result.assets, expected);
    assert.equal(calls[0].body.model, model);
    assert.equal(calls[0].auth, "Bearer old-key");
    if (output === "music") assert.equal(calls[0].body.is_instrumental, true);
    assert.deepEqual(calls.map(c => [c.method, c.path]), [
      ["POST", path], ...(output === "video" ? [["GET", query], ["GET", query]] : []),
    ]);
  });
}

for (const [status, code] of [
  ["failed", "provider_task_failed"], ["cancelled", "provider_task_failed"],
  ["running", "timeout"], ["rejected", "provider_http_error"],
]) {
  test(`generation reports ${status}`, async t => {
    const { options, calls } = await fixture(t, status);
    await assert.rejects(generate({ ...options, timeoutMs: 500 }), error => {
      assert.ok(error instanceof ProviderError);
      assert.equal(error.code, code);
      assert.equal(error.provider, "volcengine");
      assert.equal(error.model, model);
      if (status === "rejected") {
        assert.equal(error.status, 400);
        assert.equal(error.diagnosticMetadata.request_id, "r42");
        assert.doesNotMatch(error.message, /secret/);
      }
      return true;
    });
    assert.deepEqual(calls.map(c => c.method), status === "rejected" ? ["POST"] : ["POST", "GET"]);
  });
}

test("non-JSON params reject before submission and leave the client usable", async t => {
  const { options, calls } = await fixture(t);
  await assert.rejects(generate({ ...options, params: { seed: 1n } }), TypeError);
  assert.deepEqual(calls, []);
  await generate({ ...options, output: "image" });
  assert.equal(calls.length, 1);
});

test("generation requires explicit fields before submission", async t => {
  const { options, calls } = await fixture(t);
  for (const key of ["provider", "model", "prompt", "output", "apiKey"]) {
    const input = { ...options };
    delete input[key];
    await assert.rejects(generate(input), {
      name: "ProviderError", code: key === "apiKey" ? "missing_api_key" : "invalid_request",
    });
  }
  assert.deepEqual(calls, []);
});

test("queued video polls without resubmitting", async t => {
  const { options, calls } = await fixture(t, "queued");
  const result = await generate({ ...options, timeoutMs: 5000 });
  assert.equal(result.assets[0].url, "https://a/x.mp4");
  assert.deepEqual(calls.map(c => [c.method, c.path]), [
    ["POST", video], ["GET", query], ["GET", query], ["GET", query],
  ]);
});

test("abort stops local waiting and polling", { timeout: 5000 }, async t => {
  const { options, calls, polled } = await fixture(t, "running");
  const controller = new AbortController();
  const input = { ...options, signal: controller.signal };
  const result = generate(input);
  await polled;
  controller.abort();
  await assert.rejects(result, { code: "cancelled", message: /wait cancelled.*may still be running/ });
  await assert.rejects(generate(input), { code: "cancelled" });
  await new Promise(resolve => setTimeout(resolve, 1200));
  assert.deepEqual(calls.map(c => c.method), ["POST", "GET"]);
});
