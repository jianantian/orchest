// Use the installed addon and a loopback model that can only finish a turn.
const assert = require("node:assert/strict");
const http = require("node:http");
const { once } = require("node:events");
const { dirname } = require("node:path");
const { Agent, approvalSession } = require(process.argv[1]);

async function main() {
  const session = { sqlitePath: process.argv[2], sessionId: "s" };
  const { report } = await approvalSession(session);
  assert.equal(report.approvals[0].stage, "revalidate");
  const managed = process.argv[4] === "managed";
  if (managed) {
    const resource = { scope: "org", generation: "1", object: "doc", revision: "second-view", range: "all" };
    session.context = {
      allow_history: true, require_current: [resource],
      facts: { current: [resource], values: [{ resource, text: "second-view" }] },
    };
  }
  let calls = 0;
  let requests = 0;
  const denied = process.argv[4] === "denied";
  const server = http.createServer(async (req, res) => {
    const parts = [];
    for await (const part of req) parts.push(part);
    const body = JSON.parse(Buffer.concat(parts).toString());
    assert.equal(calls, 1);
    const blocks = body.messages.flatMap(m => m.content);
    assert.ok(blocks.some(b => b.type === "text" && b.text.includes(managed ? "second-view" : "first-summary")));
    assert.ok(!JSON.stringify(body).includes("first-view"));
    const edits = blocks.filter(b => b.type === "text" && b.text.includes("correct-scope"));
    assert.equal(edits.length, 1);
    assert.equal(edits[0].text, "correct-scope");
    const order = blocks.filter(b => b.type === "tool_use" || b.type === "tool_result" || b === edits[0]);
    assert.deepEqual(order.map(b => [b.type, b.id ?? b.tool_use_id ?? b.text]), [
      ["tool_use", "b"], ["tool_result", "b"], ["text", "correct-scope"],
    ]);
    requests++;
    res.writeHead(200, { "content-type": "text/event-stream" });
    for (const [event, data] of require(process.argv[3]).complete) {
      res.write("event: " + event + "\ndata: " + JSON.stringify(data) + "\n\n");
    }
    res.end();
  });
  if (!denied) {
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
  }
  try {
    const worker = new Agent({
      retry: false, name: "agent", model: "anthropic/claude-sonnet-4-6",
      systemPrompt: "Finish.", apiKey: "local-test",
      apiUrl: "http://127.0.0.1:" + (denied ? 1 : server.address().port),
    });
    worker.registerToolWithHandler("send", "fixture", { type: "object" }, input => {
      assert.deepEqual(input, { value: "effective-secret" });
      calls++;
      return "sent";
    }, { approval: "always" });
    const options = {
      ...session, observation: report.observation,
      description: { authorization_domain: "org", policy_revision: "p", tools: { send: "v1" } },
      durableApproval: { directory: dirname(session.sqlitePath), ttl_ms: 600000, key: report.approvals[0].key },
    };
    if (denied) {
      for (const context of [undefined, { allow_history: false }]) {
        const run = await worker.resumeSession({ ...options, context });
        try {
          for await (const e of run) assert.notEqual(e.type, "tool_call_started");
          const result = await run.wait();
          assert.equal(result.type, "run_failed");
          assert.match(result.error, /context authorization/);
        } finally { await run.close(); }
      }
      assert.equal(calls, 0);
      return;
    }
    const run = await worker.resumeSession(options);
    try {
      for await (const e of run) {
        if (e.type === "run_failed") assert.fail(e.error);
      }
      assert.equal((await run.wait()).type, "run_completed");
    } finally { await run.close(); }
    assert.equal(calls, 1);
    assert.equal(requests, 1);
  } finally { if (server.listening) server.close(); }
}
main().catch(error => { console.error(error); process.exitCode = 1; });
