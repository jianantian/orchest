"""Installed wheel consumer: both list and live callback entry points."""
import asyncio
import json
import os
from pathlib import Path
import sys

import orchest
from orchest import Agent

mode = sys.argv[1]
nonce = os.environ.get("VERIFY_NONCE")
agent = Agent(
    name="verify-python", model=os.environ["VERIFY_MODEL"],
    system_prompt="For each new user turn, call record_probe exactly once during that turn, using the nonce the user provides or asks you to recall from prior history. Prior calls belong to earlier turns. After the current call succeeds, reply with that exact nonce.",
    api_key_env="VERIFY_API_KEY", api_url=os.environ.get("VERIFY_API_URL"),
    max_tokens=1024, budget={"max_tool_calls": 4, "max_duration_secs": 90},
)


def record_probe(nonce: str) -> dict:
    """Write the supplied nonce to the verification journal exactly once."""
    with Path("journal.jsonl").open("a") as stream:
        stream.write(json.dumps({"nonce": nonce}) + "\n")
    return {"nonce": nonce}


agent.register_tool(record_probe, effects=["write_workspace"], approval="never")

print(json.dumps({"identity": {"pid": os.getpid(), "mode": mode,
                              "module": orchest.__file__}}), flush=True)


def observe(event):
    print(json.dumps({"event": event}), flush=True)


if mode == "stream":
    agent.run_stream(f"Record nonce: {nonce}", observe)
elif mode == "sync":
    for event in agent.run_sync(f"Record nonce: {nonce}"):
        observe(event)
elif mode in ("async", "resume"):
    async def run_session():
        session = {"sqlite_path": os.environ["VERIFY_DB"], "session_id": "verify-binding"}
        if mode == "resume":
            run = await agent.resume_session(session,
                "Call record_probe exactly once with the nonce from our previous conversation, then reply with it.")
        else:
            run = await agent.start_run(f"Record nonce: {nonce}", session=session)
        async with run:
            async for event in run:
                observe(event)
            terminal = await run.wait()
            print(json.dumps({"waited": terminal["type"]}), flush=True)
            if terminal["type"] != "run_completed":
                raise RuntimeError("async run did not complete")
    asyncio.run(run_session())
else:
    raise ValueError("mode must be sync, stream, async, or resume")
