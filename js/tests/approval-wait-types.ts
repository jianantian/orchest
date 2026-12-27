import type { Run, RuntimeEvent } from "orchest-sdk";

// Type-check the installed package. Only durable approval can pause wait().
async function checkWait(run: Run): Promise<RuntimeEvent> {
  const result = await run.wait();
  // @ts-expect-error Narrow before reading a request.
  result.request;
  switch (result.type) {
    case "request_opened": {
      const kind: "durable_tool_approval" = result.request.kind;
      break;
    }
    case "run_completed":
    case "run_failed":
    case "run_aborted":
      break;
    default: {
      const unexpected: never = result;
      return unexpected;
    }
  }
  return result;
}
