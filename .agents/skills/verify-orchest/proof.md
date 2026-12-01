# Current Session v2 proof — 2026-12-02

All eight features passed after Launch → Doctor → Drive → Cleanup on latest main
`378a56cc`, current package version 0.3.0. The target is Session v2 append-only logs,
not the historical snapshot API. Nine real DeepSeek paths cover Rust plus Python
and TypeScript sync, callback stream, async start and new-process session resume.

Rust SQLite: 7 → 13 events, 3 → 5 projected messages, step 1 → 2, budget 15 → 30.
Python and TypeScript each resumed the same run ID from new PIDs, recalled the
nonce without env/prompt injection, and preserved a 12-event prefix while growing
to 23 events. Async Run iteration/wait/close, real tool journals and archived DB
readback all passed. The passing run made 18 completions / 9,462 reported tokens.

Installed suites: Python 37 passed / 1 performance skip; Node 29 passed / 1
performance skip. Workspace test/clippy/fmt, repo lint, TS typecheck/event checks,
generated declarations and rustdoc pass. Cleanup was repeated and proof survives.

[Current-main evidence index](../../../docs/review/evidence/verify_orchest/2026-12-02-main-v2/README.md)
contains commands, versions, source hash, successful/failing attempts and the three
real SQLite DBs. Original run: `/tmp/orchest-verify-v2.STHQoA`.

The terminal-history implementation already present on main is retained for #376;
regressions now use SessionLog projection. #377 retains main's tool_callback unref
and RunSlot while forwarding legacy runStream off the JS thread. Discovery proof
uses the ordered event receiver and explicit completion, not cross-task stdout order.

Scope: actual local macOS arm64 debug packages with current main/platform npm
loading and real DeepSeek calls. No remote/container stand-in, crash/power-loss,
registry publication or other OS claim follows. Earlier sections below are
historical 1.1 snapshot evidence, not current verification.

# Extended verification — 2026-12-02

All eight mapped features passed after the generated Launch → Doctor → Drive →
Cleanup sequence. The actual local macOS checkout built and installed the Python
wheel and npm archive into isolated consumers; five live DeepSeek paths verified
streaming, real callbacks, terminal events, and independent journal readback.

- Rust live provider; Python `run_sync` and `run_stream`; TypeScript `runSync`
  and `runStream`: passed, 10 real completions / 4,476 reported tokens.
- SQLite: two separate PIDs, preserved run ID, original user/assistant history,
  3 → 5 messages, 15 → 30 budget tokens, read-only DB integrity/readback passed.
- Installed package suites: Python 22 passed, Node 11 passed (including three
  lifecycle regressions); strict TypeScript consumer compilation passed.
- Workspace test, clippy, fmt, repo lint, and TypeScript typecheck all passed.
- Cleanup removed scratch, ran idempotently, and retained all proof. Original
  successful run: `/tmp/orchest-verification-extended.opuF4b`.

Durable evidence and failure history:
[2026-12-02 evidence index](../../../docs/review/evidence/verify_orchest/2026-12-02/README.md).
Source identity: `494a3c0331ba9dbdd6bbb74ba01fedb29ab0d816e8aad1ba6a141c22ab0d9446`.
The verification exposed and repaired terminal-history loss (#376) and Node
callback lifecycle/blocking-stream bugs (#377); the evidence index includes
specs, red/green regressions, and local hotfix commits. No source/runtime assertion
was weakened or replaced with a mock to make a live journey pass.

Scope remains local debug packaging and the configured DeepSeek model, not every
provider/platform, release publication, or power-loss/crash recovery. SQLite's
model is deliberately deterministic at the public adapter boundary. No remote
machine/container stand-in was used. The earlier generation proof below is
historical and covers only the initial deterministic seed.

# Generation proof — 2026-12-02

Executed on the actual local macOS checkout using Rust 1.99.0, Cargo 1.99.0,
and Python 3.14.5. No container, remote-target stand-in, extra service, database,
credentials, or sample assets were used. Cargo fetched missing locked dependencies
and built the four existing examples. The generated helper then performed its own
Launch, Doctor, all four Drive commands, and Cleanup.

Evidence directory: `/tmp/orchest-verification.BMDvHK` (macOS canonical path
`/private/tmp/orchest-verification.BMDvHK`). All four result JSON files report
`passed: true`; each process exited zero.

| Feature | Observed proof |
| --- | --- |
| session | Both runs completed; snapshot had 2 messages; original/snapshot/resumed IDs matched; token usage increased from 15 to 30 after the second public snapshot load. |
| approval | Read ran first; exactly one write approval request preceded approved dispatch; run completed. |
| discovery | `search_tools` ran before `send_email_17`; invocation received `ops@example.com` / `Discovery worked`; run completed. |
| python | `execute_python` returned stdout `6\n`, empty stderr, and exit code 0; terminal output was `"done"`. |

Cleanup was run twice to confirm idempotence. After cleanup, scratch was absent
and all action, stdout/stderr, exit, and result files still existed; `cleanup.json`
reported `scratch_removed: true` and `evidence_retained: true`.

Two earlier assertion-format failures were retained in
`/tmp/orchest-verification.LzzKxH` and `/tmp/orchest-verification.TuA4Dr`, with
scratch removed after each. They exposed JSON-quoted terminal strings in the
example output; the harness was corrected before the passing run above.

Scope: public Rust SDK behavior using the examples' deterministic model adapters.
No live-provider call, actual email or file mutation, disk durability, Python/Node
binding build, or other unmapped surface was verified. The full workspace test and
clippy suites were not run for this skill-only addition. Temporary-directory
evidence may be purged by the OS; copy it for long-term archival.
