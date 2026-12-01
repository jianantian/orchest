# Session v2 verification on current main — 2026-12-02

All eight verify-orchest features passed against main `378a56cc` with the current
Session v2/runtime-control contract and Rust/Python/Node package version **0.3.0**.
The historical 1.1 snapshot proof stays in [the original archive](../2026-12-02/README.md)
and is not used as current proof. This was the actual local macOS arm64 checkout,
not a container or remote-target stand-in. Local artifacts are debug builds.

[passed/](passed/) contains the final Launch → Doctor → all eight Drives → Cleanup
run; [summary.json](summary.json) binds the results to the source SHA-256. Temporary
original run: `/tmp/orchest-verify-v2.STHQoA`; scratch was removed and cleanup repeated.

## Real provider

Nine public consumer entries used real `deepseek/deepseek-flash` requests at the
provider default endpoint, authenticated from DEEPSEEK_API_KEY. No mock endpoint,
provider fallback, or automatic retry was used. Each entry requires exactly one
record_probe call in that user turn, matching input/result, a real independently
read journal, nonce-bearing text chunks, positive usage and normal stop reason.

| Consumer entry | PID | Text chunks | Input + output tokens |
| --- | ---: | ---: | ---: |
| Rust AgentRun::start | 87901 | 23 | 882 |
| Python run_sync | 87922 | 26 | 998 |
| Python run_stream | 87962 | 26 | 970 |
| Python start_run / async Run | 88006 | 26 | 960 |
| Python resume_session / async Run | 88060 | 26 | 1348 |
| TypeScript runSync | 88079 | 24 | 984 |
| TypeScript runStream | 88102 | 24 | 992 |
| TypeScript startRun / async Run | 88132 | 24 | 984 |
| TypeScript resumeSession / async Run | 88171 | 24 | 1344 |

This passing run made 18 completions with 9,462 reported input+output tokens.
Per-completion cache/reasoning fields remain in the `.observed.json` records.
No cost estimate was substituted for actual usage. Action/exit files retain the
commands, PID and times; stdout retains the ordered runtime event sequence.

## Process restart and Session v2 persistence

The Rust restart journey rebuilt host configuration and used the async
AgentRun::resume_with_input(config, ...) API. No snapshot type or compatibility
shim was introduced. The resumed process received no original nonce via env or
new input; it recovered both user and terminal assistant history from the log.
Unconfigured resume was checked for SessionError::NotConfigured.

- Rust: 7 → 13 events, 3 → 5 messages, step 1 → 2, usage 15 → 30, unchanged run ID.
- Python: independent start/resume PIDs 88006 / 88060, run ID
  `e671bc46-278c-45e4-8767-9b8e940b47a8`, 12 → 23 log events.
- TypeScript: PIDs 88132 / 88171, run ID
  `42df827b-973e-46f1-bbd8-ee14f8c04761`, 12 → 23 log events.

Both bindings consumed async events to EOF, then called Run.wait and closed their
owned run. Their second processes rebuilt agents/tools and recalled the nonce
through real provider requests without nonce injection. Every log retained its
exact prior event prefix and appended a contiguous new suffix with growing usage.

Public SessionStore.read / SessionLog projection was compared against independent
read-only SQLite metadata/event queries. Schema version is 2; event sequences
are 1..N and match their SQLite row keys. Read-only integrity checks and comparisons
were repeated on the archived databases after cleanup. Copies use SQLite backup,
so a WAL is not accidentally omitted.

Proof: [restart result](passed/restart.result.json),
[before projection/log](passed/restart.before.json), [after](passed/restart.after.json),
[Python result](passed/python-binding.result.json), [TypeScript result](passed/typescript-binding.result.json).
Actual retained databases: [Rust](passed/restart.sqlite),
[Python](passed/python-binding.sqlite), [TypeScript](passed/typescript-binding.sqlite).
This proves orderly process restart, not SIGKILL/power-loss or callback serialization.

## Installed packages and lifecycle

Maturin built a real cp311-abi3 wheel, installed into a disposable Python 3.12 venv.
The native addon was built by Cargo, staged with the actual main/platform package
metadata and licenses, then packed by the repository's pack-node-sdk.sh. Both local
orchest-sdk and orchest-sdk-darwin-arm64 tarballs were installed offline. The
TypeScript consumer imported orchest-sdk through public exports/types and loaded
the installed platform package, with no direct-addon shortcut or old package name.

- Python suite: **37 passed, 1 performance test skipped**, [output](passed/python-package-tests.stdout.txt).
- Node suite: **29 passed, 1 performance test skipped**, [output](passed/node-package-tests.stdout.txt).
- [Strict TypeScript consumer](passed/typecheck-binding.exit.json) exited zero.
- [Artifact hashes and platform](passed/packages.json), installed module/package
  identities and hashes are retained in the manifest/observations.

Upstream JS test helpers (event JSON and Python session/TTS fixtures) were copied
beside the installed wrapper solely as verification scaffolding. They are not
published package contents, do not replace the live journeys, and were removed
with scratch. This local proof does not claim release builds, registry publication,
or correctness on another OS; GitHub SDK CI provides separate build evidence.

## Conflict resolution and repairs

Main already records terminal assistant events and unrefs registered callbacks.
Those implementations are retained intact. No actor/session snapshot append was
reintroduced for #376; its regressions now assert current SessionLog projections
for EndTurn, MaxTokens, after-model rewrite and exactly-once tool turns.

For #377, legacy Node runStream now forwards on the shared runtime while retaining
RunSlot reservation, attach/join, active callback ownership and cancel/drain/join
on serialization failure. Existing idle handler unref is kept. The child-process
stream test proves return-before-callback and natural exit without process.exit.

The tool discovery example now emits completion evidence from the same receiver
as Started/RunCompleted. Its verifier orders those receiver events, independently
checks exactly one real callback and its input, and validates completion JSON.
It does not confuse independent callback stdout timing with runtime event order.

## Required checks

All workspace tests, Clippy with warnings denied, fmt, repository lint, TypeScript
typecheck and event-wire/variant checks passed. Declaration generation matches
main. Rustdoc with warnings denied also completed successfully. Commands, timing,
exit status and outputs live in [checks/](checks/).

## Failed attempts and retained proof

All attempts cleaned scratch and retained their original receipts:

- attempt-01-package-fixtures: installed JS tests needed upstream Python fixture
  helpers. They were copied as scaffolding; no test was dropped.
- attempt-02-turn-scope: the real model interpreted “exactly once” as a whole-session
  restriction. The prompt now says once per user turn; journal/tool assertions remain strict.
- attempt-03-interleaved-stdout: every live path passed, but the old discovery
  validator imposed an order on independent producer/receiver stdout. The current
  proof adds ordered completion events and retains actual input/count checks.

All results, raw event logs, independent journal readbacks and three actual SQLite
DBs survived cleanup. [secret-scan.json](secret-scan.json) records a scan for configured
KEY/TOKEN/SECRET values without retaining any values. Future /maintain-verification-skill
runs should keep the map aligned with current public APIs.
