# Verification-blocking session and Node lifecycle repair

## Background

The verify-orchest real SQLite process-restart journey found that a normally
completed run persists the original user history and consumed budget, but omits
the final assistant response. `run_one_step` terminates before the tool phase,
which is currently the only place appending assistant content.

## Scope

Preserve accepted, after-model-hook-rewritten assistant content in the durable
conversation for normal EndTurn and truncated MaxTokens completions, before
terminal hooks and snapshot persistence. Keep tool-turn history exactly once.
Also repair Node FFI lifecycle: idle registered callbacks must not pin Node,
and runStream must deliver callbacks without blocking the JS thread.
No public JS/TS API or session schema changes, crash recovery, or v2 event-log redesign.

## Success

A separately started SQLite consumer recovers the original user and assistant
messages, retains the run ID, continues with new input, and persists increased
budget/history. Regression checks cover EndTurn, MaxTokens, and tool-turn duplication.

## Issue

- [001 — Terminal history](issues/001-terminal-history/spec.md)

- [002 — Node callback lifecycle](issues/002-node-callback-lifecycle/spec.md), [#377](https://github.com/jianantian/orchest/issues/377).
