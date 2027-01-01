"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { Agent, generate, startAsrStream, streamSynthesize, transcribe } = require("orchest-sdk");

function record(phase, operation, fields) {
  console.log(JSON.stringify({ phase, operation, ...fields }));
}

async function main() {
  const entry = require.resolve("orchest-sdk");
  const addons = Object.keys(require.cache).filter(file => file.endsWith(".node"));
  assert.equal(addons.length, 1);
  const version = file => JSON.parse(fs.readFileSync(file, "utf8")).version;
  console.log(JSON.stringify({ identity: {
    path: entry, native: addons[0], pid: process.pid,
    version: version(path.join(path.dirname(entry), "../package.json")),
    nativeVersion: version(path.join(path.dirname(addons[0]), "package.json")),
  }}));
  await assert.rejects(startAsrStream({
    provider: "volcengine", model: "Private/A/vNext:7", format: "pcm", sampleRate: 16000,
    apiKey: "fixture-key", apiUrl: process.env.FIXED,
  }, () => {}), { code: "invalid_request" });
  console.log(JSON.stringify({ fixed_asr: "invalid_request" }));
  let retained;
  for (const phase of ["A", "B", "rollback"]) {
    const slot = phase === "B" ? "B" : "A";
    const model = `Private/${slot}/vNext:7`;
    const apiUrl = process.env.HTTP + "/" + slot;
    const apiKey = "fixture-key";
    const agent = new Agent({ name: "routing", systemPrompt: "Echo",
      model: "openai/chat/" + model, apiKey, apiUrl, maxTokens: 32 });
    const events = await agent.runSync(phase);
    const text = events.filter(e => e.type === "model_stream_chunk" && e.delta.Text)
      .map(e => e.delta.Text.delta).join("");
    assert.equal(events.at(-1).type, "run_completed");
    assert.equal(events.at(-1).output, text);
    const calls = events.filter(e => e.type === "model_call_completed");
    assert.equal(calls.length, 1);
    record(phase, "chat", { text, usage: calls[0].tokens });
    const transcript = await transcribe(Buffer.from("pcm"), {
      provider: "aliyun", model, format: "mp3", apiKey, apiUrl: apiUrl + "/asr",
    });
    record(phase, "asr", { text: transcript });
    const segments = [];
    const session = await startAsrStream({
      provider: "aliyun", model, format: "pcm", sampleRate: 16000, apiKey,
      apiUrl: process.env.WSS + "/asr/" + slot, options: { ca_cert_pem: process.env.CA },
    }, event => { if (event.kind === "stable") segments.push(event.text); });
    await session.sendAudio(Buffer.alloc(320));
    session.finish();
    await session.wait();
    record(phase, "streaming", { text: segments.join("") });
    const options = { provider: "volcengine", model, prompt: phase, apiKey, apiUrl, timeoutMs: 20000 };
    const image = await generate({ ...options, output: "image" });
    record(phase, "image", { assets: image.assets });
    const music = await generate({ ...options, provider: "minimax", output: "music", music: { instrumental: true } });
    record(phase, "music", { assets: music.assets });
    const video = generate({ ...options, output: "video" });
    const stream = await streamSynthesize(phase, {
      provider: "volcengine", voice: "speaker-" + slot, format: "mp3", apiKey,
      apiUrl: process.env.WSS + "/" + slot,
      providerOptions: { ca_cert_pem: process.env.CA, resource_id: "resource-" + slot },
    });
    const iterator = stream[Symbol.asyncIterator]();
    const { value } = await iterator.next();
    assert.equal(value.kind, "audio");
    assert.deepEqual(Buffer.from(value.audio), Buffer.from("ID3" + phase));
    const current = { phase, stream, iterator, video };
    if (phase === "A") { retained = current; continue; }
    for (const item of phase === "B" ? [current, retained] : [current]) {
      assert.equal((await item.iterator.next()).value.kind, "done");
      assert((await item.iterator.next()).done);
      record(item.phase, "tts", { usage: await item.stream.usage() });
      record(item.phase, "video", { assets: (await item.video).assets });
    }
  }
}
main().catch(error => { console.error(error); process.exitCode = 1; });
