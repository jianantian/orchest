import { Agent, type RuntimeEvent } from "@orchest/sdk";
import { appendFileSync } from "node:fs";

const mode = process.argv[2];
const nonce = process.env.VERIFY_NONCE!;
const agent = new Agent({
  name: "verify-typescript", model: process.env.VERIFY_MODEL!,
  systemPrompt: "Call record_probe exactly once with the user's nonce. After success reply with that exact nonce.",
  apiKeyEnv: "VERIFY_API_KEY", apiUrl: process.env.VERIFY_API_URL,
  maxTokens: 1024, budget: { maxToolCalls: 2, maxDurationSecs: 90 },
});
agent.registerToolWithHandler<{ nonce: string }, { nonce: string }>(
  "record_probe", "Write the supplied nonce to the verification journal exactly once.",
  { type: "object", properties: { nonce: { type: "string" } }, required: ["nonce"] },
  (input) => {
    appendFileSync("journal.jsonl", JSON.stringify({ nonce: input.nonce }) + "\n");
    return { nonce: input.nonce };
  },
);
console.log(JSON.stringify({ identity: { pid: process.pid, mode,
  package: require.resolve("@orchest/sdk") } }));

function observe(event: RuntimeEvent): void {
  console.log(JSON.stringify({ event }));
}

async function main(): Promise<void> {
  if (mode === "sync") {
    for (const event of await agent.runSync(`Record nonce: ${nonce}`)) observe(event);
  } else if (mode === "stream") {
    await new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("stream timed out")), 90_000);
      agent.runStream(`Record nonce: ${nonce}`, (event) => {
        observe(event);
        if (["run_completed", "run_failed", "run_aborted"].includes(event.type)) {
          clearTimeout(timer);
          if (event.type === "run_completed") resolve();
          else reject(new Error(`terminal event: ${event.type}`));
        }
      });
    });
  } else throw new Error("mode must be sync or stream");
}
main().catch((error: unknown) => { console.error(error); process.exitCode = 1; });
