"""One-shot image, video and music generation."""

import json
from typing import Any, Literal, NotRequired, TypedDict, Unpack

from .orchest_py import _generate


class GenerationOptions(TypedDict):
    provider: str
    model: str
    output: Literal["image", "video", "music"]
    prompt: str
    service: NotRequired[str]
    api_key: NotRequired[str]
    api_key_env: NotRequired[str]
    api_url: NotRequired[str]
    timeout_ms: NotRequired[int]
    params: NotRequired[dict[str, Any]]
    music: NotRequired[dict[str, Any]]


class GenerationAsset(TypedDict):
    kind: Literal["url", "bytes"]
    role: Literal["primary", "preview", "cover"]
    media_type: str | None
    url: NotRequired[str]
    data: NotRequired[list[int]]


class GenerationResult(TypedDict):
    assets: list[GenerationAsset]
    diagnostic_metadata: NotRequired[dict[str, Any]]
    duration_secs: NotRequired[float]
    timed_text: NotRequired[dict[str, Any]]
    track_meta: NotRequired[list[dict[str, Any]]]


async def generate(**options: Unpack[GenerationOptions]) -> GenerationResult:
    """Submit once and wait up to timeout_ms (default 300000) for the assets.

    Cancelling the coroutine stops local waiting. The provider may still finish
    the job. This call cannot resume an unfetched job.
    """
    return json.loads(await _generate(json.dumps(options)))
