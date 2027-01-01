"""Read the root result after event EOF. Keep previews out of committed text."""
import asyncio
import json
import sys

from orchest import Agent


async def main(url, cases):
    agent = Agent(name="delivery", model="anthropic/claude-sonnet-4-6",
                  system_prompt="Reply briefly.", api_key="loopback", api_url=url, retry=True)
    for case in cases:
        preview = None
        async with await agent.start_run(case) as run:
            async for event in run:
                if event["type"] == "model_stream_chunk":
                    delta = event["delta"]
                    text = delta.get("Text") if isinstance(delta, dict) else None
                    if preview is None and isinstance(text, dict) and text.get("delta"):
                        preview = text["delta"]
                        if case == "cancel" and not run.cancel("user"):
                            raise RuntimeError("cancel not accepted")
            end = await run.wait()

        delivered = None
        if end["type"] == "run_completed":
            result = end["stop_reason"]
            text = end["output"]
            if result == "EndTurn" and isinstance(text, str) and text.strip():
                delivered = text
        elif end["type"] == "run_aborted":
            result = end["cancel_reason"]
        elif end["type"] == "run_failed":
            result = "failed"
        elif end["type"] == "request_opened":
            result = "waiting"
        else:
            raise RuntimeError("missing outcome")
        print(json.dumps([case, preview, result, delivered]))


if __name__ == "__main__":
    asyncio.run(main(sys.argv[1], sys.argv[2:]))
