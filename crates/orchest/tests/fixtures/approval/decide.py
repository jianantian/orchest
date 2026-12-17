"""Inspect or answer offline through an isolated wheel installation."""
import asyncio
import json
import sys

from orchest import approval_session


async def main():
    session = {"sqlite_path": sys.argv[1], "session_id": "s"}
    report = (await approval_session(session))["report"]
    print(json.dumps(report))
    key = report["approvals"][0]["key"]
    reply = {"key": key, "action": "approve", "audit": "private-audit"}
    if sys.argv[2] == "approve":
        answer = await approval_session(session, reply)
        assert answer["decision"]["stage"] == "revalidate"
    if sys.argv[2] == "done":
        answer = await approval_session(session, reply)
        assert answer["decision"]["stage"] == "settled"
        assert (await approval_session(session))["report"] == report


asyncio.run(main())
