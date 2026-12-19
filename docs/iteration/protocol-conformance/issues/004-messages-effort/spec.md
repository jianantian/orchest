# Preserve Messages effort and tool continuation through ELSS

## Background

The ELSS Messages factory synthesizes a fixed token budget for an effort-only request. The gateway rejects this request even though adaptive thinking succeeds.

## Goal and scope

Select thinking by deployment policy and explicit request settings, independent of model names. Keep other providers and route selection unchanged.

## Acceptance criteria

- [x] An arbitrary ELSS Messages model receives adaptive effort without an inferred budget or an increased output limit. Preserve explicit budgets and Off.
- [x] A streamed tool call and signed thinking block survive a second request with matching tool result. Verify real two-turn completion, one tool side effect and final streamed text.
- [x] No error-triggered protocol switches or duplicate model/tool dispatch. Recheck the RC.4 workspace and release gates.

## Qualification · 2026-12-19

The public Rust consumer used `elss/messages/claude-haiku-5-5` with default effort and no budget override. The initial live-provider drive failed to connect. Once TLS recovered, a fresh invocation of the same compiled consumer passed the two-turn validator and independent journal readback. The successful run did not reuse any previous turn.

| Step | Terminal state | Evidence |
| --- | --- | --- |
| First model call | ToolUse | Signed thinking, eight argument fragments, 29 input and 109 output tokens |
| record_probe | Completed once | Journal value matched the generated nonce |
| Second model call | EndTurn | Signed thinking, four text fragments, 30 input and 60 output tokens. Final text exactly matched the journal value. |

The synthetic test uses an opaque model ID and verifies the signature and tool result ID in the second request. Live evidence applies only to this ELSS deployment. No credential, reasoning text or signature is stored here.

Workspace tests passed (1,520 passed, 11 ignored), as did formatting, lint, Clippy, both release version checks and the eight-crate publish dry run. Installed Python and Node tests passed with one skip each.
