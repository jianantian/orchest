"use strict";

const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const http = require("node:http");
const path = require("node:path");
const test = require("node:test");

const sdk = process.env.ORCHEST_NODE_TEST_PACKAGE || path.resolve(__dirname, "../..");

function child(source) {
  return new Promise((resolve, reject) => {
    const proc = spawn(process.execPath, ["-e", source], { stdio: ["ignore", "pipe", "pipe"] });
    let output = "";
    let timedOut = false;
    proc.stdout.on("data", (data) => { output += data; });
    proc.stderr.on("data", (data) => { output += data; });
    const timer = setTimeout(() => { timedOut = true; proc.kill("SIGKILL"); }, 5000);
    proc.once("error", (error) => { clearTimeout(timer); reject(error); });
    proc.once("exit", (code) => { clearTimeout(timer); resolve({ code, timedOut, output }); });
  });
}

function setup() {
  return `const { Agent } = require(${JSON.stringify(sdk)});
    globalThis.agent = new Agent({ name: "lifecycle", model: "anthropic/claude-sonnet-4-6",
      systemPrompt: "Use the tool", apiKey: "local-fixture", maxTokens: 256 });`;
}

test("registered JavaScript tool does not pin an idle process", async () => {
  const result = await child(setup() + `
    agent.registerToolWithHandler("echo", "Echo", {type:"object"}, () => ({ok:true}));
    console.log("registered");`);
  assert.equal(result.timedOut, false, result.output);
  assert.equal(result.code, 0, result.output);
  assert.match(result.output, /registered/);
});

test("registered async and poll handlers do not pin an idle process", async () => {
  const result = await child(setup() + `
    agent.registerAsyncToolWithHandler("echo", "Echo", {type:"object"},
      () => ({job_id:"job"}), () => ({status:"completed", result:{ok:true}}));
    console.log("registered");`);
  assert.equal(result.timedOut, false, result.output);
  assert.equal(result.code, 0, result.output);
});

test("runStream returns and delivers JavaScript tool and terminal callbacks", async () => {
  let requests = 0;
  const server = http.createServer(async (req, res) => {
    for await (const _ of req) { /* drain the real adapter's request */ }
    requests++;
    res.writeHead(200, { "content-type": "text/event-stream" });
    const emit = (event, data) => res.write(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
    emit("message_start", { message: { usage: { input_tokens: 10 } } });
    if (requests === 1) {
      emit("content_block_start", { content_block: { type: "tool_use", id: "call-1", name: "echo" } });
      emit("content_block_delta", { delta: { type: "input_json_delta", partial_json: "{}" } });
      emit("content_block_stop", {});
      emit("message_delta", { delta: { stop_reason: "tool_use" }, usage: { output_tokens: 3 } });
    } else {
      emit("content_block_start", { content_block: { type: "text" } });
      emit("content_block_delta", { delta: { type: "text_delta", text: "ok" } });
      emit("content_block_stop", {});
      emit("message_delta", { delta: { stop_reason: "end_turn" }, usage: { output_tokens: 2 } });
    }
    emit("message_stop", {});
    res.end();
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  try {
    const port = server.address().port;
    const result = await child(`
      const { Agent } = require(${JSON.stringify(sdk)});
      globalThis.agent = new Agent({name:"stream", model:"anthropic/claude-sonnet-4-6",
        systemPrompt:"Use echo", apiKey:"local-fixture", maxTokens:256,
        apiUrl:"http://127.0.0.1:${port}/v1/messages"});
      agent.registerToolWithHandler("echo", "Echo", {type:"object"}, () => {
        console.log("tool-called"); return {ok:true};
      });
      agent.runStream("Use echo then finish", (event) => {
        if (event.type === "run_completed") console.log("terminal:" + event.output);
        if (event.type === "run_failed") console.error("failed:" + event.error);
      });
      console.log("returned");`);
    assert.equal(result.timedOut, false, result.output);
    assert.equal(result.code, 0, result.output);
    assert.equal(requests, 2, result.output);
    assert.match(result.output, /tool-called/);
    assert.equal((result.output.match(/terminal:ok/g) || []).length, 1, result.output);
    assert.ok(result.output.indexOf("returned") < result.output.indexOf("tool-called"), result.output);
  } finally {
    await new Promise((resolve) => server.close(resolve));
  }
});
