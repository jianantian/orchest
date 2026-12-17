"""Inspect or answer offline through an isolated wheel installation."""
import asyncio
import json
import sys

from orchest import approval_session, reliable_input


async def main():
    session = {"sqlite_path": sys.argv[1], "session_id": "s"}
    report = (await approval_session(session))["report"]
    print(json.dumps(report))
    key = report["approvals"][0]["key"]
    reply = {"key": key, "action": "approve", "audit": "private-audit"}
    if sys.argv[2] == "approve":
        wait = report["approvals"][0]
        assert wait["stage"] == "waiting"
        correction = {
            "address": key["address"],
            "command": {"submit": {
                "id": "edit", "role": "user",
                "mode": {"correction": {"work": wait["work"]}},
                "content": [{"Text": "correct-scope"}],
            }},
        }
        saved = await reliable_input(session, correction)
        assert saved["receipt"]["status"]["state"] == "accepted"
        assert await reliable_input(session, correction) == saved
        answer = await approval_session(session, reply)
        assert answer["decision"]["stage"] == "revalidate"
    if sys.argv[2] == "done":
        answer = await approval_session(session, reply)
        assert answer["decision"]["stage"] == "settled"
        assert (await approval_session(session))["report"] == report


asyncio.run(main())
