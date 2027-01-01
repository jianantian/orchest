# Orchest verification map

This is the maintained seed map for public Rust SDK consumer journeys. Read it
before selecting coverage; a passing entry proves only that entry and its listed
sub-features, not all of Orchest.

## Baseline preconditions

- Follow `../SKILL.md` Launch from the checkout root; keep CONTROL and RUN.
- Use a fresh `/tmp/orchest-verification.*` evidence directory and a successful doctor.
- The deterministic examples need no credentials/server; live entries require provider
  credentials. Each process starts with its own working directory.
- Run each feature at most once per evidence directory; fresh runs preserve earlier failures.
- The original four examples and `restart` use a deterministic model boundary.
  `model-routing` uses loopback HTTP and WSS with a temporary OpenSSL certificate.
  The other three extended features require real credentials; no mock fallback is allowed.
- Use `launch --extended` for restart and bindings/provider coverage. See SKILL.md
  for isolated wheel/npm installation and credential selection.

## Driving conventions

Use `control-orchest drive --run "$RUN" --feature ID` before cleanup. The helper
invokes the real compiled example, not a test-only endpoint. Capture action,
stdout/stderr, exit, result, and any relevant side-effect readback. Fail an unmet
precondition with a reason. Never count an unexecuted entry point as verified.
Run cleanup on success and failure; retain evidence. The initial generation proof
is recorded in `../proof.md`.

## Features

| ID | Journey | Public SDK entry points driven by the example |
| --- | --- | --- |
| session | [Persist and resume](session.md) | `AgentRun::start`, `SessionStore::read`, `SessionLog`, async `AgentRun::resume_with_input` |
| approval | [Approve risky tools](approval.md) | `ToolRegistry::register`, `Approval::WhenRisky`, `respond(request_id, response)` |
| discovery | [Discover deferred tools](discovery.md) | `enable_tool_search`, built-in `search_tools`, discovered Tool execution |
| python | [Execute trusted Python](python.md) | `code_execution_executor`, `BareSubprocessExecutor`, `execute_python` |
| model-routing | [Pinned artifacts and routing](model-routing.md) | Rust consumer, installed wheel and npm packages, Chat, ASR, TTS, Rust Realtime, image, music and video |
| live-provider | [Live provider](live-provider.md) | provider umbrella factory, `AgentRun::start`, streamed text, real tool journal |
| restart | [SQLite process restart](restart.md) | SQLite-backed start, process exit, log projection, missing-config rejection, `resume_with_input` |
| python-binding | [Installed Python package](python-binding.md) | wheel import, tool decorator, `run_sync`, `run_stream`, `start_run`, `resume_session`, async Run |
| typescript-binding | [Installed TypeScript package](typescript-binding.md) | npm package exports/types, tool handler, `runSync`, `runStream`, `startRun`, `resumeSession`, async Run |

The existing `basic_agent_run` example, Python's `run()` alias, MCP connections,
multimodal endpoints, crash recovery, release packaging and other demo routes are
not covered by these entries. One feature's proof does not cover another path.

## Local runtime tests

Use the local checks in [SKILL.md](../SKILL.md) for [streaming](streaming.md),
[approval and denial](approval.md#driving-approval-and-denial-with-cargo), and
[skill reads](skill-reads.md). These Cargo tests run without a control process.
