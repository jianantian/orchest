import { Agent } from "orchest-sdk";

function textDelta(value: unknown): string | null {
  if (!value || typeof value !== "object" || !("Text" in value)) return null;
  const text = value.Text;
  if (!text || typeof text !== "object" || !("delta" in text)) return null;
  return typeof text.delta === "string" && text.delta.length > 0 ? text.delta : null;
}

async function main(url: string, cases: string[]) {
  const agent = new Agent({
    name: "delivery", model: "anthropic/claude-sonnet-4-6",
    systemPrompt: "Reply briefly.", apiKey: "loopback", apiUrl: url, retry: true,
  });
  for (const name of cases) {
    const run = await agent.startRun(name);
    try {
      let preview: string | null = null;
      for await (const event of run) {
        if (event.type !== "model_stream_chunk") continue;
        const delta = textDelta(event.delta);
        if (preview === null && delta !== null) {
          preview = delta;
          if (name === "cancel" && !run.cancel("user")) throw Error("cancel not accepted");
        }
      }
      const end = await run.wait();
      let delivered: string | null = null;
      let result: unknown = "unknown";
      switch (end.type) {
        case "run_completed":
          result = end.stop_reason;
          if (result === "EndTurn" && typeof end.output === "string" && end.output.trim()) {
            delivered = end.output;
          }
          break;
        case "run_aborted": result = end.cancel_reason; break;
        case "run_failed": result = "failed"; break;
        case "request_opened": result = "waiting"; break;
      }
      console.log(JSON.stringify([name, preview, result, delivered]));
    } finally {
      await run.close();
    }
  }
}

main(process.argv[2], process.argv.slice(3)).catch(error => {
  console.error(error);
  process.exitCode = 1;
});
