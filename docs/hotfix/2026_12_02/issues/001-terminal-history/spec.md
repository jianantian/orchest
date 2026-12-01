# 001 — Preserve terminal assistant history under Session v2

GitHub: [#376](https://github.com/jianantian/orchest/issues/376).

## Background

The original 1.1 SQLite restart journey lost the final assistant response in its
snapshot. Main at `378a56cc` now records accepted AssistantMessage events before
RunEnded in its Session v2 log. PR #378 retains that implementation; re-applying
the old snapshot append would duplicate history and resurrect a removed API.

## Goal / scope

Keep the current actor/session implementation and port regression tests and
consumer verification to SessionStore.read, SessionLog projection, and async
AgentRun::resume_with_input(config, ...). Host configuration is rebuilt after
process exit. No snapshot compatibility layer or session schema change.

## Acceptance Criteria

- [x] No-tool EndTurn and MaxTokens completions project the accepted assistant content exactly once and preserve stop reason.
- [x] After-model hook rewrites, rather than rejected/original blocks, appear in the durable projected history.
- [x] Tool-use assistant turns and the terminal assistant turn each occur once.
- [x] An independent process reopens SQLite and restores user AND assistant history with the same run ID, increased history/step/budget, and no nonce supplied to the resumed process.
- [x] Schema 2 metadata and contiguous event rows match the public projection; resume preserves every old event and appends new ones.
- [x] Resume without host session configuration returns SessionError::NotConfigured.

## Plan / validation

1. Read current session/log.rs, store.rs, sqlite.rs and run/mod.rs; preserve main actor append/checkpoint logic.
2. Port terminal_history.rs to public SessionLog projections and retain EndTurn, MaxTokens, rewrite, and exactly-once tool coverage.
3. Drive SQLite save/exit/reopen/resume and independent metadata/event-row readback.
4. Retain current proof separately from historical 1.1 proof; required workspace checks pass.

Evidence: `docs/review/evidence/verify_orchest/2026-12-02-main-v2/`.
