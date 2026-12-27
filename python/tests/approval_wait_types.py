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
    elif result["type"] == "run_aborted":
        assert_type(result["reason"], str | None)
    else:
        assert_never(result)
    return result
