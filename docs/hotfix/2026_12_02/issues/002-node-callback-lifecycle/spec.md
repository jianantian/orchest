# 002 — Unblock legacy Node streaming on the current SDK

GitHub: [#377](https://github.com/jianantian/orchest/issues/377).

## Background

The original 1.1 installed consumer completed a live provider/tool run but stayed
alive for 120 seconds. Main now centralizes idle callback unref in tool_callback
and introduces RunSlot plus async Run APIs. Its legacy runStream still block_on
waits on the JS thread, preventing JavaScript tool/event callbacks from executing.

## Goal / scope

Preserve current tool_callback unref, RunSlot reserve/attach/join, cancellation,
ToolEffects, and SDK Run APIs. Move only legacy runStream forwarding onto the
shared async runtime. Serialization failure still cancels/drains/joins the owned
run; the background error is logged. No public signature or policy changes.

## Acceptance Criteria

- [x] Idle sync and async/poll handler registration permits natural Node exit.
- [x] Legacy runStream returns before callbacks, executes the real JavaScript tool, emits exactly one terminal completion, releases the run, and exits naturally.
- [x] The installed orchest-sdk main/platform packages load the built addon through the public loader; strict TypeScript consumption succeeds.
- [x] Live sync, callback stream, async startRun and new-process resumeSession all validate the nonce, actual journal write, streamed response, positive usage and successful terminal state.
- [x] Async Run iteration reaches EOF before wait, close releases resources, and resumed processes preserve run identity plus an immutable event prefix with growing budget.
- [x] Installed Python/Node suites, workspace test/clippy/fmt, repo lint, event-wire checks and TypeScript typecheck pass.

## Plan / validation

1. Retain main registration/run-slot logic while resolving merge conflicts; move legacy forwarding off the JS thread.
2. Preserve child-process lifecycle regressions and run the complete installed package suites with their upstream fixture helpers.
3. Exercise both legacy delivery APIs and modern async/session APIs against the real provider in separate processes; never add process.exit or mock fallback.
4. Retain current-main and historical proof separately, then update PR #378 and its review state.

Discovery proof additionally orders event-receiver records and verifies explicit
ToolCallCompleted data, rather than imposing an order on independent callback
and receiver stdout tasks. Actual callback arguments and count remain checked.

Evidence: `docs/review/evidence/verify_orchest/2026-12-02-main-v2/`.
