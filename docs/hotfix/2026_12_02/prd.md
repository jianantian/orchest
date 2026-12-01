# Verification and lifecycle hotfix on the 2.0 contracts

## Background

The original 1.1 verification found missing terminal assistant snapshots (#376)
and Node callback lifecycle/blocking delivery (#377). Main at `378a56cc` has since
adopted Session v2 append-only logs, ToolEffects, SDK Run handles, and platform
npm packages; current Rust/SDK package version is 0.3.0. PR #378 must preserve
these changes while adapting the verification harness and regressions.

## Scope

- Keep main's assistant-log recording and exactly-once projection; port #376
  regression tests to SessionLog/SessionProjection instead of resurrecting snapshots.
- Keep main's unreferenced tool callbacks and RunSlot occupancy/cancellation;
  move legacy Node runStream event forwarding off the JS thread for #377.
- Verify separate-process SQLite log reopen/resume, the configured live provider,
  installed Python wheel and installed main/platform npm packages. Cover sync,
  callback streaming, async Run iteration/wait, and binding session restart.
- Retain the historical 1.1 proof as historical, add fresh evidence on the current
  main API, run required checks, push and mark PR #378 ready once verified.

## Out of scope

No API compatibility layer, schema migration from snapshots, crash/power-loss
proof, new provider implementation, release publication, or changes to 2.0 policy.

## Issues

- [001 — Terminal history](issues/001-terminal-history/spec.md), #376.
- [002 — Node callback lifecycle](issues/002-node-callback-lifecycle/spec.md), #377.
