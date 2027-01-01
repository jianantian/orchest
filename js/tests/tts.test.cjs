"use strict";

const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { existsSync } = require("node:fs");
const path = require("node:path");
const readline = require("node:readline");
const { test } = require("node:test");
const { ProviderError, startTtsDuplex, streamSynthesize, synthesize } = require("../index.js");

test("TTS through the installed native package", { timeout: 25000 }, async () => {
  const local = path.join(__dirname, "sdk-tts-server.py");
  const fixture = existsSync(local) ? local : path.join(__dirname, "../../crates/orchest/tests/fixtures/sdk-tts-server.py");
  const child = spawn(process.env.PYTHON || "python3", [fixture], { stdio: ["ignore", "pipe", "inherit"] });
  const lines = readline.createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const waitClosed = async () => assert.equal((await lines.next()).value, "closed");
  try {
    const { endpoint, ca } = JSON.parse((await lines.next()).value);
    const options = {
      provider: "minimax", voice: "fixture", format: "mp3", apiKey: "fixture-key",
      apiUrl: endpoint + "/one-shot", providerOptions: { ca_cert_pem: ca },
    };
    const bytes = [0, 97, 255];
    const result = await synthesize("Hello.", { ...options, model: "Private/Team-A/vNext:2" });
    assert(result.audio instanceof Uint8Array);
    assert.deepEqual([...result.audio], bytes);
    assert.equal(result.format, "mp3");
    assert.equal(result.usage.model, "Private/Team-A/vNext:2");
    assert.equal(result.usage.billed_characters, 6);
    assert.equal(result.usage.audio_duration_ms.value, 125);
    await waitClosed();

    const stream = await streamSynthesize("Hello.", options);
    const events = [];
    for await (const event of stream) events.push(event);
    assert.deepEqual(events.map(event => event.kind), ["audio", "done"]);
    assert.deepEqual([...events[0].audio], bytes);
    assert.equal(events[0].context_id, null);
    assert.equal((await stream.usage()).outcome, "completed");
    await waitClosed();

    options.apiUrl = endpoint + "/duplex";
    const duplex = await startTtsDuplex(options);
    const eventsRead = duplex[Symbol.asyncIterator]();
    const expect = async (kind, fields = {}) => {
      const { value } = await eventsRead.next();
      assert.equal(value.kind, kind);
      for (const [key, expected] of Object.entries(fields)) assert.equal(value[key], expected);
      return value;
    };
    const first = expect("audio", { context_id: 1, flush_id: null });
    await duplex.append("First.");
    assert.deepEqual([...(await first).audio], bytes);
    await duplex.flush();
    await expect("flush_accepted", { context_id: 1, flush_id: 1 });
    await expect("flushed", { context_id: 1, flush_id: 1 });
    await duplex.append("Cancel.");
    await expect("audio", { context_id: 2 });
    const cancelling = performance.now();
    await duplex.cancel();
    await expect("cancelled", { context_id: 2 });
    const cancelMs = performance.now() - cancelling;
    await duplex.append("Third.");
    await expect("audio", { context_id: 3 });
    const closing = performance.now();
    await duplex.close();
    await duplex.close();
    await expect("context_ended", { context_id: 3 });
    await expect("session_closed");
    assert.equal((await eventsRead.next()).done, true);
    assert.equal((await duplex.usage()).input_characters, 19);
    await waitClosed();

    const closeMs = performance.now() - closing;

    const aligned = await startTtsDuplex({
      ...options, model: "speech-2.8-turbo", options: { require_capabilities: ["words"] },
    });
    await aligned.append("Hello.");
    await aligned.close();
    const output = [];
    for await (const event of aligned) output.push(event);
    assert.deepEqual(output.map(e => e.kind), ["audio", "words", "context_ended", "session_closed"]);
    assert.deepEqual(output[1], {
      kind: "words", context_id: 1, flush_id: null, audio_start_sequence: 1,
      words: [{ text: "Hello.", start_ms: 0.25, end_ms: 112 }],
    });
    await waitClosed();

    await assert.rejects(startTtsDuplex({
      ...options, model: "private", options: { require_capabilities: ["words"] },
    }), error => error instanceof ProviderError && error.code === "unsupported_option");

    await assert.rejects(async () => {
      const fatal = await startTtsDuplex(options);
      await fatal.append("error");
      for await (const event of fatal) assert.fail("unexpected event " + event.kind);
    }, error => error instanceof ProviderError && error.code === "invalid_api_key");
    await waitClosed();

    let aborting;
    await assert.rejects(async () => {
      const early = await startTtsDuplex(options);
      await early.append("Abort.");
      for await (const event of early) {
        if (event.kind === "audio") {
          aborting = performance.now();
          throw new Error("handler");
        }
      }
    }, /handler/);
    await waitClosed();
    if (process.env.ORCHEST_TTS_BENCHMARK) {
      console.log(`Node cancel_ms=${cancelMs.toFixed(2)} close_ms=${closeMs.toFixed(2)} abort_ms=${(performance.now() - aborting).toFixed(2)}`);
    }
  } finally {
    child.kill();
  }
});

test("TTS fixture performance", {
  skip: !process.env.ORCHEST_TTS_BENCHMARK, timeout: 25000,
}, async () => {
  const local = path.join(__dirname, "sdk-tts-server.py");
  const fixture = existsSync(local) ? local : path.join(__dirname, "../../crates/orchest/tests/fixtures/sdk-tts-server.py");
  const child = spawn(process.env.PYTHON || "python3", [fixture], { stdio: ["ignore", "pipe", "inherit"] });
  try {
    const lines = readline.createInterface({ input: child.stdout })[Symbol.asyncIterator]();
    const { endpoint, ca } = JSON.parse((await lines.next()).value);
    const options = {
      provider: "minimax", voice: "fixture", format: "mp3", apiKey: "fixture-key",
      apiUrl: endpoint + "/one-shot", providerOptions: { ca_cert_pem: ca },
    };
    for (const pause of [0, 100, 0, 100, 0, 100]) {
      const start = performance.now();
      let first;
      let total = 0;
      for await (const event of await streamSynthesize("benchmark", options)) {
        if (event.kind !== "audio") continue;
        if (first === undefined) {
          first = performance.now() - start;
          await new Promise(resolve => setTimeout(resolve, pause));
        }
        total += event.audio.length;
      }
      assert.equal(total, 128 * 4096);
      console.log(`Node pause_ms=${pause} first_ms=${first.toFixed(2)} total_ms=${(performance.now() - start).toFixed(2)}`);
    }
  } finally {
    child.kill();
  }
});

test("TTS transport and provider recovery", { timeout: 20000 }, async () => {
  const local = path.join(__dirname, "sdk-tts-server.py");
  const fixture = existsSync(local) ? local : path.join(__dirname, "../../crates/orchest/tests/fixtures/sdk-tts-server.py");
  const child = spawn(process.env.PYTHON || "python3", [fixture], { stdio: ["ignore", "pipe", "inherit"] });
  const lines = readline.createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const waitClosed = async () => {
    const deadline = AbortSignal.timeout(3000);
    let onAbort;
    try {
      const result = await Promise.race([
        lines.next(),
        new Promise((_, reject) => {
          onAbort = () => reject(new Error("fixture socket did not close"));
          deadline.addEventListener("abort", onAbort, { once: true });
        }),
      ]);
      assert.equal(result.value, "closed");
    } finally {
      deadline.removeEventListener("abort", onAbort);
    }
  };
  try {
    const { endpoint, ca } = JSON.parse((await lines.next()).value);
    const options = {
      provider: "minimax", voice: "fixture", format: "mp3", apiKey: "fixture-key",
      apiUrl: endpoint + "/one-shot", providerOptions: { ca_cert_pem: ca },
    };
    const truncated = await streamSynthesize("truncate", options);
    const received = [];
    await assert.rejects(async () => {
      for await (const event of truncated) received.push(event.kind);
    }, error => error instanceof ProviderError && error.code === "provider_stream_error");
    assert.deepEqual(received, ["audio"]);
    assert.equal((await truncated.usage()).outcome, "failed");
    await waitClosed();

    const stalled = await streamSynthesize("stall", options);
    const iterator = stalled[Symbol.asyncIterator]();
    assert.equal((await iterator.next()).value.kind, "audio");
    await stalled.abort();
    await waitClosed();
    await iterator.return();

    const volc = { ...options, provider: "volcengine", apiUrl: endpoint + "/volcengine" };
    const volcEvents = [];
    for await (const event of await streamSynthesize("MP3", volc)) volcEvents.push(event);
    assert.equal(volcEvents[0].format, "mp3");
    assert.deepEqual(Buffer.from(volcEvents[0].audio), Buffer.from("ID3fixture"));
    assert.equal(volcEvents[1].kind, "done");
    await waitClosed();
    const result = await synthesize("MP3", {
      ...volc, format: "pcm16_le", options: { audio_params: { format: "mp3" } },
    });
    assert.equal(result.format, "mp3");
    assert.deepEqual(Buffer.from(result.audio), Buffer.from("ID3fixture"));
    await waitClosed();

    await assert.rejects(
      streamSynthesize("Hi", { ...volc, format: "aac", apiUrl: "invalid" }),
      error => error instanceof ProviderError && error.code === "unsupported_audio_format",
    );

    const duplex = await startTtsDuplex({ ...options, apiUrl: endpoint + "/duplex" });
    await duplex.append("oversized");
    await duplex.append("queue-full");
    await duplex.append("Recovered.");
    await duplex.close();
    const events = [];
    for await (const event of duplex) events.push(event);
    assert.deepEqual(events.map(event => event.kind), ["error", "error", "audio", "context_ended", "session_closed"]);
    assert.deepEqual(events.slice(0, 2).map(event => [event.code, event.status, event.fatal]), [
      ["invalid_request", null, false],
      ["provider_http_error", 429, false],
    ]);
    await waitClosed();
  } finally {
    child.kill();
  }
});

test("ASR control through the installed native package", { timeout: 25000 }, async () => {
  const { startAsrStream } = require("../index.js");
  const local = path.join(__dirname, "sdk-tts-server.py");
  const fixture = existsSync(local) ? local : path.join(__dirname, "../../crates/orchest/tests/fixtures/sdk-tts-server.py");
  const child = spawn(process.env.PYTHON || "python3", [fixture], { stdio: ["ignore", "pipe", "inherit"] });
  const lines = readline.createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  try {
    const { endpoint, ca } = JSON.parse((await lines.next()).value);
    for (const mode of ["cancel", "stall", "normal"]) {
      const events = [];
      const stream = await startAsrStream({
        format: "pcm", sampleRate: 16000, provider: "aliyun", apiKey: "fixture-key",
        apiUrl: endpoint + "/asr", options: {
          ca_cert_pem: ca, stall: mode === "stall",
          orchest_stream: { diagnostics: true, timing: true, finish_timeout_ms: mode === "stall" ? 50 : 5000 },
        },
      }, event => { events.push(event); });
      if (mode === "cancel") stream.cancel();
      else {
        await stream.sendAudio(Buffer.from("pcm"));
        stream.finish();
      }
      if (mode === "normal") {
        await stream.wait();
        assert.deepEqual(events.filter(e => "text" in e).map(e => e.text), ["draft", "", "final"]);
        assert.equal(events.at(-1).kind, "session_closed");
        assert.equal(events[0].data.begin_ms, 0);
      } else {
        await assert.rejects(stream.wait(), { code: mode === "cancel" ? "cancelled" : "timeout" });
      }
      assert.equal(events.at(-2).data.type, "stream_diagnostics");
      assert.equal((await lines.next()).value, "closed");
    }
  } finally { child.kill(); }
});
