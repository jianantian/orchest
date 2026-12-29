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
    case "run_failed":
      if (result.diagnostic?.source === "model") {
        const delay: number | null = result.diagnostic.retry_after_secs;
      } else if (result.diagnostic?.source === "tool_batch") {
        const index: number | null = result.diagnostic.call_index;
        const ran: false = result.diagnostic.executed;
      }
      break;
    case "run_completed":
    case "run_aborted":
      break;
    default: {
      const unexpected: never = result;
      return unexpected;
    }
  }
  return result;
}

import { readResults, type ResultQuery, type LocalSession } from "orchest-sdk";
async function checkResults(session: LocalSession, query: ResultQuery) {
  const page = await readResults(session, query);
  if (page.kind === "error") return page.error;
  for (const { outcome } of page.results) {
    // @ts-expect-error Only a completed result has output.
    outcome.output;
    switch (outcome.kind) {
      case "completed": return outcome.output;
      case "failed": return outcome.failure_kind;
      case "aborted": return outcome.cancel_reason;
      default: {
        const unexpected: never = outcome;
        return unexpected;
      }
    }
  }
}
