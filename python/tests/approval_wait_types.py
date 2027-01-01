"""Type-check against the installed wheel, without running a model."""
from typing import Literal, assert_never, assert_type

from orchest import Run, RuntimeEvent


async def check_wait(run: Run) -> RuntimeEvent:
    result = await run.wait()
    result["request"]  # type: ignore[typeddict-item]  # Narrow before reading a request.
    if result["type"] == "request_opened":
        assert_type(result["request"]["kind"], Literal["durable_tool_approval"])
    elif result["type"] == "run_completed":
        _ = result["output"]
    elif result["type"] == "run_failed":
        assert_type(result["error"], str)
        detail = result.get("diagnostic")
        if detail and detail["source"] == "model":
            assert_type(detail["retry_after_secs"], int | None)
        elif detail and detail["source"] == "tool_batch":
            assert_type(detail["call_index"], int | None)
            assert_type(detail["executed"], Literal[False])
    elif result["type"] == "run_aborted":
        assert_type(result["reason"], str | None)
    else:
        assert_never(result)
    return result


async def check_results() -> None:
    from orchest import read_results

    result = await read_results(
        {"session_id": "s", "sqlite_path": "session.db"},
        {"address": {"session_id": "s", "scope": "db", "instance": "id"}},
    )
    if result["kind"] == "page":
        assert_type(result["through"], int)
        for record in result["results"]:
            outcome = record["outcome"]
            if outcome["kind"] == "completed":
                assert_type(outcome["stop_reason"], str | dict[str, str])
            elif outcome["kind"] == "failed":
                _ = outcome["failure_kind"]
            elif outcome["kind"] == "aborted":
                _ = outcome["cancel_reason"]
            else:
                assert_never(outcome)
