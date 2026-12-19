# Validate whole tool turns and gate protocol replays in CI

## Background

At 27bcf697, the RC.4 audit observed effects in 36 of 120 malformed streams on each backend. The terminal snapshot alone loses identity, ordering and refusal evidence.

## Goal and scope

Validate the three typed generation streams before dispatch. Preserve message boundaries. Check the whole batch against the request and tool definitions before approval. Keep the raw client separate and never choose behavior by model name.

## Acceptance criteria

- [x] Reject contradictory envelope, identity, block, argument and terminal evidence before effects. Preserve valid splits, usage tails, signed thinking and parallel calls.
- [x] Enforce explicit tool choice, cardinality and input shape before the first local or MCP call. Preserve Responses phase per message.
- [x] Run the original audit plus additional negative cases in CI. Check no approval, dispatch, side effect or continuation on rejected calls, and positive two-turn controls.
- [x] Verify the final tree with workspace, package, release and real-provider checks. Record residual limits.

## Verification and limits

The local CI replay preserved all 192 baseline inputs byte for byte and added 18 cases. Each backend blocked 189 cases before permission checks and completed 21 two-turn controls. Run `bash scripts/protocol-audit/run.sh` without credentials. The harness checks tool effects independently through a local journal or the MCP server.

Workspace tests, MSRV, Clippy, version checks and installed SDK tests passed locally. Live checks covered OpenAI Responses and ELSS Messages. The TypeScript Messages journey passed on a fresh retry after a transport failure. Chat used loopback fixtures. Live evidence applies only to those deployments. An accepted protocol terminal ends the stream. Per-call hook failures cannot undo earlier effects.
