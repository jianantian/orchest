# 002 — Node callback lifecycle and streaming dispatch

GitHub: [#377](https://github.com/jianantian/orchest/issues/377).

## Background

The installed TypeScript consumer completed a real DeepSeek request, invoked its
JavaScript tool, emitted RunCompleted, then failed to exit within 120 seconds.
Evidence: `/tmp/orchest-verification-extended.rZu5Us/typescript-binding-sync.stdout.txt`
and `.exit.json`. Registered tool ThreadsafeFunctions retain the event loop.
Code inspection also found `runStream` uses `Runtime::block_on` on the JavaScript
thread, preventing queued JavaScript tool/event callbacks from running.

## Goal / scope

Fix only Node FFI lifecycle/delivery: idle registered handlers must not pin the
Node event loop, and runStream must return promptly while keeping its event
callback alive until the runtime finishes. No public JS/TS signature changes,
no process.exit workaround in the verification consumer, and no runtime policy changes.

## Acceptance Criteria

- [x] A Node consumer registering a synchronous tool exits normally without explicit process.exit.
- [x] Registering async tool/poll handlers also does not pin an idle process.
- [x] runStream returns before the first callback, executes a real JavaScript tool callback, delivers exactly one RunCompleted, and exits normally.
- [x] Installed TypeScript package runSync and runStream both pass the real-provider nonce/journal journey without force-exit.
- [x] Workspace tests, clippy, fmt, and repo lint pass; Node child-process regressions fail before and pass after repair.

## Plan

1. Reproduce with bounded Node child processes and a local HTTP fixture only at the production provider boundary; keep these tests separate from live-provider proof.
2. Unref registered tool handler TSFNs on the JS thread; leave the active streaming event TSFN referenced.
3. Move runStream's event-forwarding work onto the shared async runtime so the JS event loop is free to execute callbacks.
4. Rebuild the isolated npm package, run regressions and the live sync/stream journeys, then retain evidence after cleanup.
