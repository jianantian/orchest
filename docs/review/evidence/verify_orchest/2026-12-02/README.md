> Historical 1.1 snapshot proof. Current Session v2 proof and resolved integration
> are recorded in the [current-main evidence index](../2026-12-02-main-v2/README.md).

# verify-orchest extended verification — 2026-12-02

All eight mapped features passed using the actual local macOS checkout. The final
run is [passed/](passed/); [summary.json](summary.json) records coverage, source
identity, checks, and local hotfix commits. No container/remote-target stand-in was
used. These are local debug builds, not release/registry/cross-platform proofs.

## Real provider

Model requested: `deepseek/deepseek-flash`, provider default endpoint
(`https://api.deepseek.com/v1/chat/completions` in this checkout), authenticated
using `DEEPSEEK_API_KEY`. No endpoint override, localhost provider, fake model,
automatic fallback, or retry was used in these five paths. Each performs two
provider completions around an actual `record_probe` tool call. Only synthetic
nonces were sent. The successful run used 4,476 reported input+output tokens in
total; token usage and reasoning/cache details are retained, not inferred costs.

| Consumer / public entry | Text chunks | Input + output tokens | Result |
| --- | ---: | ---: | --- |
| Rust `AgentRun::start` | 31 | 896 | [live-provider.result.json](passed/live-provider.result.json) |
| Python `Agent.run_sync` | 30 | 868 | [python-binding-sync.observed.json](passed/python-binding-sync.observed.json) |
| Python `Agent.run_stream` | 21 | 892 | [python-binding-stream.observed.json](passed/python-binding-stream.observed.json) |
| TypeScript `Agent.runSync` | 23 | 912 | [typescript-binding-sync.observed.json](passed/typescript-binding-sync.observed.json) |
| TypeScript `Agent.runStream` | 23 | 908 | [typescript-binding-stream.observed.json](passed/typescript-binding-stream.observed.json) |

For each path, its action, timestamped process exit, JSONL runtime events, provider
configuration without secrets, observed usage, and copied journal are in `passed/`.
The validator requires one tool invocation with the nonce, matching tool output,
streamed text, successful terminal stop reason, and exactly one journal row read
independently after process exit. TypeScript exits naturally; no force-exit was added.

## Persistence after process restart

[restart.result.json](passed/restart.result.json): save PID 53000 exited before
resume PID 53020 started. Run ID `4a21b038-8aaf-40c7-bdc0-4079ad955686` was preserved.
History grew from 3 to 5 messages and persisted usage from 15 to 30 tokens.

The resume process did not receive the original marker via env or new input; it
recovered user AND final assistant history through the public SQLite store. It
also verified that a detached snapshot is rejected until the store is reattached.
Separate read-only SQLite connections verified row identity, budget/history
updates, and `PRAGMA integrity_check`. The archived DB was checked again after
cleanup and exactly matched the final snapshot JSON.

- [Before](passed/restart.before.json), [after](passed/restart.after.json).
- [Actual SQLite database](passed/restart.sqlite).
- [Save command](passed/restart-save.action.json), [save exit](passed/restart-save.exit.json),
  [resume command](passed/restart-resume.action.json), [resume exit](passed/restart-resume.exit.json).

The model is deterministic only at the public adapter boundary in this journey.
This proves orderly process exit/reopen and follow-up recovery, not crash/power-loss
recovery, multi-writer durability, or reconstruction of unserializable callbacks.

## Python / TypeScript package verification

Maturin built the real Python wheel; it was installed into a disposable venv and
imported there. Cargo built the Node addon, staged with the actual JS wrapper and
package metadata, packed it, and installed the tarball offline into a separate npm
consumer. TypeScript compiled strictly against package exports/public types and
ran the emitted JS. See [packages.json](passed/packages.json) for artifact hashes,
not registry publication claims. Runtime module/package paths and hashes prove
which installed artifacts were used before scratch cleanup.

- Installed Python package suite: **22 passed**, [output](passed/python-package-tests.stdout.txt).
- Installed Node package suite: **11 passed**, including three child-process
  lifecycle regressions, [output](passed/node-package-tests.stdout.txt).
- Strict consumer compile: [command](passed/typecheck-binding.action.json),
  [exit zero](passed/typecheck-binding.exit.json).
- Live binding results: [Python](passed/python-binding.result.json),
  [TypeScript](passed/typescript-binding.result.json).

Package suites use local provider fixtures where the production boundary permits
it. They are separate from the real DeepSeek journeys above. Test files copied
beside the installed JS wrapper are verification scaffolding, not published package contents.

## Defects found and repaired

1. **Missing terminal assistant history**, [#376](https://github.com/jianantian/orchest/issues/376):
   the terminating response was never appended before persistence hooks. Local
   commit `6f6e469` retains accepted/hook-rewritten terminal content once and adds
   EndTurn/MaxTokens/tool-turn regression coverage. The [before-fix regression](checks/terminal-history-before.txt)
   failed both tests; final workspace tests pass them.
2. **Node idle handles / blocked streaming**, [#377](https://github.com/jianantian/orchest/issues/377):
   tool callback TSFNs pinned the event loop, and runStream blocked the JS thread.
   Local commit `be2f973` unrefs idle handlers and moves event forwarding onto the
   shared async runtime. All three [before-fix lifecycle regressions](node-regression-before/tests.txt)
   failed; the installed Node suite and both real TypeScript paths now pass.

At verification time both repair commits lived on `codex/verify-session-terminal`
in `.worktrees/verify-session-terminal`, and the `iteration/v2_0` checkout carried
the identical uncommitted patch. This evidence snapshot predates publication.
The hotfix branch now also contains the verification skill and this evidence;
`summary.json` retains the original verification-time state. No merge was performed. [hotfix.patch](hotfix.patch) includes the
specs, tests, source changes, and changelog.

## Final checks

All commands below exited zero on the final checkout, with
`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, `CARGO_INCREMENTAL=0`
to bound disk use. Commands, timing, output, and exits are retained in `checks/`.

- [Workspace tests](checks/final-workspace-tests.json): `cargo test --locked --workspace`.
- [Clippy](checks/final-workspace-clippy.json): `cargo clippy --locked --workspace --all-targets -- -D warnings`.
- [Format](checks/final-workspace-fmt.json): `cargo fmt --check`.
- [Repo lint](checks/final-repo-lint.json): `bash scripts/lint-check.sh`.
- [TypeScript](checks/final-typescript-typecheck.json): `npm run typecheck`.

The original deterministic session/approval/discovery/Python-execution features
also passed again; their result files are in `passed/`. They retain their earlier
limits (simulated file/email tools and trusted execution, not a sandbox).

## Failed attempts, cleanup, and retention

Failed attempts remain separate, with scratch removed after every one:

- `attempt-01-offline-dependency`: SQLite dependency was not yet cached; allow build downloads.
- `attempt-02-node-types`: the isolated TS compile required explicit Node ambient types.
- `attempt-03-missing-assistant`: real SQLite restart exposed the session defect.
- `attempt-04-stream-parser`: real streams include a unit/string Start variant; validator corrected.
- `attempt-05-node-keeps-alive`: real RunCompleted, actual journal write, then a 120-second Node exit timeout.
- `attempt-06-napi-env`: napi v2 requires the unqualified imported `Env` spelling for injection.
- `checks/initial-*`: a full debug build exhausted disk; only regenerable Cargo
  caches were cleaned, then all checks reran with debug symbols/incremental disabled.

The final run's cleanup was executed twice. `scratch` is absent while all eight
results, transcripts, independent journal readbacks, and the real SQLite DB remain.
[location.json](passed/location.json) records the original temporary run path and
this durable archive. [cleanup.json](passed/cleanup.json) confirms cleanup.
[secret-scan.json](secret-scan.json) records an exact-value scan against configured
KEY/TOKEN/SECRET values without retaining any values. Evidence stays in this
repository until explicitly removed; the original `/tmp` copies may be purged by the OS.

## PR baseline boundary

This run validated the pre-2.0 snapshot API at `b6c3369` (crate version 1.1.0).
When preparing the PR, remote main had advanced to `378a56cc` (91 commits ahead)
and removed the snapshot API. A merge-tree check found conflicts in CHANGELOG.md,
`crates/orchest/src/run/actor.rs`, and `crates/orchest-node/src/lib.rs`.
The PR is intentionally a draft preserving the tested historical baseline;
it does not claim 2.0 compatibility or green CI on current main.
