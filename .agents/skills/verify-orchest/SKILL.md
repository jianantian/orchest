---
name: verify-orchest
description: Verify Orchest's public Rust, installed Python, and TypeScript SDKs against a live provider, real tool side effects, and SQLite session recovery across process restarts, plus deterministic runtime examples. Use after runtime/provider/binding changes and retain auditable evidence.
---

# Verify Orchest

Orchest is a library. Drive its public consumer APIs rather than private runtime
setters. Read [features/README.md](features/README.md) before selecting coverage.
This harness contains four existing deterministic examples and four extended
journeys: real provider, SQLite restart, installed Python wheel, and installed npm
package consumed by compiled TypeScript. It does not change SDK behavior.

Use the current checkout's `CONVENTIONS.md` and `docs/iteration/roadmap.md` as the
engineering contract. The fixtures in this skill are consumer applications, not
new runtime APIs. Real network calls are opt-in through extended feature drives;
there is no mock fallback or automatic switch to a different provider.

## Launch

Requirements: Unix/macOS, Rust/Cargo (MSRV 1.87), Python 3.11+ for bindings (`.venv/bin/python`
if available, otherwise `python3`), `uv`, `maturin`, Node >=18, npm, and the repo's
TypeScript dev dependencies (`npm ci` if `node_modules/.bin/tsc` is missing).
The basic examples alone require Python 3.9+ for the control helper. Builds can
fetch dependencies from crates.io/PyPI; npm installation of the local archive
uses offline mode. No server, port, test account, or manual database seed is needed.

From the repository root, run this in one shell. Evidence is outside scratch,
in a fresh run directory. For durable repo evidence use the named directory below;
it must be empty at launch. Never reuse an earlier run or erase a failed attempt.

```bash
CONTROL="$PWD/.agents/skills/verify-orchest/scripts/control-orchest"
EVIDENCE="$PWD/docs/review/evidence/verify_orchest"
mkdir -p "$EVIDENCE"
RUN="$(mktemp -d "$EVIDENCE/run.XXXXXX")"
printf 'Evidence: %s\n' "$RUN"
trap '"$CONTROL" cleanup --run "$RUN"' EXIT
"$CONTROL" launch --run "$RUN" --extended
"$CONTROL" doctor --run "$RUN"
"$CONTROL" drive --run "$RUN" --feature restart
"$CONTROL" drive --run "$RUN" --feature live-provider
"$CONTROL" drive --run "$RUN" --feature python-binding
"$CONTROL" drive --run "$RUN" --feature typescript-binding
"$CONTROL" cleanup --run "$RUN"
trap - EXIT
test ! -e "$RUN/scratch"
cat "$RUN/cleanup.json" "$RUN/"*.result.json
```

Launch exits zero with `ready: true` only after all requested artifacts exist and
match hashes. It builds the four registered Rust examples with `cargo build --locked
-p orchest --message-format=json`, plus the following isolated consumers:

1. Copies `fixtures/consumer.rs` into `RUN/scratch/consumer`. The generated Cargo
   manifest depends on local `orchest` with `sqlite-session`, the `orchest-provider`
   umbrella with `llm`, tokio, async-trait, and serde_json. It seeds its lockfile
   from the workspace lock, builds via `cargo build --manifest-path ... --target-dir
   <repo>/target`, and retains the resolved `consumer.Cargo.lock`. Resolving the
   new consumer package may download missing crates; the production workspace's
   Cargo.lock is not rewritten.
2. Creates `RUN/scratch/venv` with `uv venv`, runs `maturin build --locked
   --interpreter <run-venv>/bin/python --out <scratch>/wheels`, and installs the
   single wheel with `uv pip install --no-deps`. Imports must resolve inside the
   run's venv, not the source tree or the user's environment. Installs pytest into
   that disposable venv and runs `python/tests` against the installed wheel.
3. Runs `cargo build --locked -p orchest-node --message-format=json`, stages the
   resulting debug addon with the real `package.json` and `js/` wrapper, then
   `npm pack --ignore-scripts`. Installs that tarball offline into an isolated
   TypeScript consumer, then compiles `fixtures/binding.ts` with `tsc --strict`.
   The driver imports `@orchest/sdk` through its package exports/types, not the
   native addon directly. This is local debug package validation, not release
   packaging, cross-platform support, or registry publication verification.
   Copies the existing `js/tests` into the installed package as verification
   scaffolding and runs `node --test` there, including bounded child-process
   lifecycle regressions. These provider-fixture tests are separate from live proof.

Builds default to `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`,
and `CARGO_INCREMENTAL=0` to bound cache size; explicit environment settings win.
These settings are recorded with each action. All exact build commands, working
directories, outputs, exits, and PIDs are captured in the run's action/exit files. Cargo caches are shared, but copied
binaries, installed bindings, runtime HOME/TMPDIR, journals, and SQLite files are
per-run. Do not edit sources while launching/driving. No persistent server or PTY
is needed: each drive is a short-lived consumer process. Different runs can
coexist; Cargo may serialize cache access. Do not double-drive the same RUN.

For the original four examples only, omit `--extended`; then select `session`,
`approval`, `discovery`, or `python`. No credentials are required for these or
for `restart` (the latter needs the extended build).

## Doctor

```bash
"$CONTROL" doctor --run "$RUN"
```

This read-only command verifies checkout/source identity (Rust, Python, JS/TS,
fixture/helper sources, package manifests and locks), copied executable hashes,
and installed binding/consumer artifacts. A failed/incomplete build cannot pass.
It reports whether the extended surfaces were built. It does not validate remote
credentials: only a completed live request does that. Run doctor whenever anything
looks off. Changed sources or missing artifacts require a fresh run. After cleanup,
doctor is expected to fail because scratch binaries have been removed.

## Drive

```bash
"$CONTROL" drive --run "$RUN" --feature live-provider
"$CONTROL" drive --run "$RUN" --feature restart
"$CONTROL" drive --run "$RUN" --feature python-binding
"$CONTROL" drive --run "$RUN" --feature typescript-binding
"$CONTROL" drive --run "$RUN" --feature session
"$CONTROL" drive --run "$RUN" --feature approval
"$CONTROL" drive --run "$RUN" --feature discovery
"$CONTROL" drive --run "$RUN" --feature python
```

Each feature can be attempted once per RUN, preserving earlier failures. Every
drive runs doctor first. Children have bounded timeouts and isolated working
folders. A failed/missing precondition produces `passed: false`, never a silent
skip or fake-provider success. Always run cleanup after failures too.

Live configuration is loaded from environment, then the repo's `.env` as fallback
(with shell quoting/comments supported, no shell execution or variable expansion).
Default model: `deepseek/deepseek-flash`. The corresponding nonempty
`DEEPSEEK_API_KEY` is required. Override using `VERIFY_MODEL`, `VERIFY_KEY_ENV`
(the source key's environment-variable name), `VERIFY_API_KEY`, and optionally
`VERIFY_API_URL`. Otherwise `<PROVIDER>_API_URL` is honored if present, or the
provider's built-in endpoint is used. Overrides must be HTTPS, without embedded
credentials, query, fragment, or loopback hosts. The selected model/endpoint and
key variable name are recorded; key material is passed only through child env
and redacted in memory before logs are written. Do not source or print `.env`.

Each live entry asks the real model to call `record_probe` exactly once with a
random nonce, then reply with that nonce. The tool really writes an owned journal;
the harness independently reads it and validates the callback input/result,
streamed text chunks, positive provider token usage, and successful terminal
stop reason. Rust uses at most 4 steps with 1024 output tokens per completion;
bindings cap tool calls at 2 and duration at 90 seconds, with an outer 120-second
process limit. No automatic retries: a provider failure remains failed evidence.
A successful full extended run normally makes 10 completions (two each for Rust,
Python sync/stream, and TypeScript sync/stream), billed by the configured provider.

SQLite restart uses a deterministic model only at the existing public adapter
boundary. The first process creates a real SQLite snapshot through AgentRun and
exits. The second has no marker in its environment/input, reloads the snapshot,
checks missing-store rejection, reattaches the store, and calls
`AgentRun::resume_with_input`. The resumed model must recall the marker from saved
history. A separate SQLite read-only connection checks identity, history growth,
increased budget, and database integrity. This proves orderly process restart,
not power-loss/crash recovery or resuming unserializable callbacks.

## Evidence

Retain these files outside `RUN/scratch`:

- `manifest.json`, `packages.json`, `consumer.Cargo.lock`: source/build identities,
  installed artifact hashes, wheel/npm archive hashes, resolved consumer dependencies.
- `python-package-tests.*`, `node-package-tests.*`, `typecheck-binding.*`: installed
  package regressions (including natural Node exit/stream callback checks) and strict types.
- `*.action.json`, `*.stdout.txt`, `*.stderr.txt`, `*.exit.json`: actual command,
  cwd, start/end times, child PID, event sequence, and exit status, including builds.
- `<feature>.doctor.json`, `<feature>.result.json`: readiness and coverage outcome.
- `*.provider.json`, `*.observed.json`, `*.journal.jsonl`: selected real endpoint,
  callback identity, nonces, text-chunk counts, token usage, and independent file readback.
- `restart-save.*`, `restart-resume.*`, `restart.before.json`, `restart.after.json`,
  `restart.sqlite`: distinct process identities, persisted state before/after, and
  the actual synthetic-data SQLite database for independent rechecking.
- `cleanup.json`: scratch removal status. Proof must still exist after cleanup.

The helper waits for process exit before starting the second restart process.
For bindings, `sync` proves collected events, and `stream` proves actual event
callback delivery; Python's `run()` alias is not separately exercised. Neither a
zero exit nor a final output alone is sufficient. Failed events, missing streaming,
missing callbacks or missing journal mutations fail validation. Basic example
proof retains its original limits: in-memory persistence, simulated file/email
tools, and trusted Python execution. They do not establish the extended paths.

See [proof.md](proof.md) for executed results and the durable evidence index.
Unmapped surfaces include MCP, multimodal providers, actual email delivery,
other storage backends, demo CLIs, crash recovery, and release/registry packaging.
Do not infer verification of these surfaces from a passing mapped entry.

## Cleanup

```bash
"$CONTROL" cleanup --run "$RUN"
test ! -e "$RUN/scratch"
test -s "$RUN/restart.result.json"
test -s "$RUN/restart.sqlite"
```

Cleanup validates checkout ownership and deletes only this run's scratch. It is
idempotent and retains all proof, including the database copy. Shared build caches
and the user's venv/addon are left intact. Children are reaped before drive returns;
on interruption/timeout only the process group created by that command is killed.
Never kill by name. After an uncatchable parent termination inspect owned action
and exit evidence before terminating any orphan; cleanup does not guess PIDs.

## Helpers

`scripts/control-orchest` is executable. Its invocations are shown above;
`"$CONTROL" --help` lists all feature IDs and `--extended`. It imports the internal
`scripts/extended.py` module (not a standalone command). Rust/Python/TypeScript
fixtures are compiled/installed/driven automatically; no fixture reverse engineering
is required. Keep recipes current with `/maintain-verification-skill`.
