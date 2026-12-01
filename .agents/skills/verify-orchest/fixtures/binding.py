"""Installed wheel consumer: both list and live callback entry points."""
import json
import os
from pathlib import Path
import sys

import orchest
from orchest import Agent

mode = sys.argv[1]
nonce = os.environ["VERIFY_NONCE"]
agent = Agent(
    name="verify-python", model=os.environ["VERIFY_MODEL"],
    system_prompt="Call record_probe exactly once with the user's nonce. After success reply with that exact nonce.",
    api_key_env="VERIFY_API_KEY", api_url=os.environ.get("VERIFY_API_URL"),
    max_tokens=1024, budget={"max_tool_calls": 2, "max_duration_secs": 90},
)


@agent.tool
def record_probe(nonce: str) -> dict:
    """Write the supplied nonce to the verification journal exactly once."""
    with Path("journal.jsonl").open("a") as stream:
        stream.write(json.dumps({"nonce": nonce}) + "\n")
    return {"nonce": nonce}


print(json.dumps({"identity": {"pid": os.getpid(), "mode": mode,
                              "module": orchest.__file__}}), flush=True)


def observe(event):
    print(json.dumps({"event": event}), flush=True)


if mode == "stream":
    agent.run_stream(f"Record nonce: {nonce}", observe)
elif mode == "sync":
    for event in agent.run_sync(f"Record nonce: {nonce}"):
        observe(event)
else:
    raise ValueError("mode must be sync or stream")
