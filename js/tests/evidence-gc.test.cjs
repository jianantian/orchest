"use strict";

const assert = require("node:assert/strict");
const { mkdtempSync, rmSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const test = require("node:test");
const { Agent, EvidenceStore } = require("../index.js");

function fixture(t) {
  const directory = mkdtempSync(join(tmpdir(), "orchest-gc-"));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  return {
    open: () => EvidenceStore.open(join(directory, "evidence.sqlite")),
    // Omit sessionId so validation rejects before any provider setup.
    session: (evidence) => ({ sqlitePath: join(directory, "session.sqlite"), evidence }),
  };
}

function makeAgent() {
  return new Agent({ name: "gc-test", model: "test", apiKey: "unused", systemPrompt: "unused" });
}

const missingSession = { code: "session_not_configured" };

for (const operation of ["startRun", "resumeSession"]) {
  test(`${operation} releases a young evidence wrapper safely during GC`, async (t) => {
    const { open, session } = fixture(t);
    const agent = makeAgent();
    for (let i = 0; i < (global.gc ? 300 : 1); i++) {
      const options = session(await open());
      const pending = operation === "startRun"
        ? agent.startRun("test", undefined, options)
        : agent.resumeSession(options);
      global.gc?.({ type: "minor" });
      await assert.rejects(pending, missingSession);
    }
  });
}

test("concurrent starts and resumes can share one evidence store during GC", async (t) => {
  const { open, session } = fixture(t);
  const options = session(await open());
  const agents = Array.from({ length: 32 }, makeAgent);
  for (let round = 0; round < 80; round++) {
    const calls = agents.map((agent, i) => assert.rejects(
      (i + round) % 2 === 0
        ? agent.startRun("test", undefined, options)
        : agent.resumeSession(options),
      missingSession,
    ));
    global.gc?.({ type: "minor" });
    await Promise.all(calls);
  }
});
