# 001 — Preserve terminal assistant history

GitHub: [#376](https://github.com/jianantian/orchest/issues/376).

## Background

The public `RunHookContext.final_messages` contract describes final conversation
history. A SQLite consumer started from an empty store completed with `stored`,
but a new process observed only system/user messages in the saved snapshot.
Failure evidence: `/tmp/orchest-verification-extended.vIEOAH/restart-resume.stdout.txt`.
The cause is assistant append living only in `run_tool_and_handoff_phase`, after
`run_one_step` has already returned on EndTurn/MaxTokens.

## Goal / scope

Append the accepted model response exactly once before terminal hook invocation
for EndTurn and MaxTokens. Preserve hook-rewritten blocks and existing successful
tool-turn behavior. Do not retain rejected/aborted model content or alter public APIs.

## Acceptance Criteria

- [x] When a no-tool EndTurn completes, the persisted snapshot contains its assistant content exactly once.
- [x] When a no-tool MaxTokens response completes, the truncated assistant content is persisted exactly once and stop reason remains MaxTokens.
- [x] When after_model rewrites accepted terminal content, only the rewritten content appears in the snapshot.
- [x] When a response dispatches tools, each assistant ToolUse turn still occurs exactly once.
- [x] When a separate process reopens SQLite, the resumed adapter receives original user and terminal assistant history; saved budget/history increase with the same run ID.

## Plan

1. Read `run/actor.rs`, `session/persistence_hook.rs`, `session/sqlite.rs`, public hook contexts, and existing run tests.
2. Move accepted assistant-history append into the common post-model path before successful terminal hooks; remove the tool-phase-only append.
3. Add public-API integration regression coverage for EndTurn/MaxTokens, hook rewrite, and exactly-once tool turns; prove it fails before the fix.
4. Run the SQLite separate-process journey and the workspace test, clippy, fmt, and lint checks; add an Unreleased changelog entry.
