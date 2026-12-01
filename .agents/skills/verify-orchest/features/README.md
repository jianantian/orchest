# Orchest verification map

This is the maintained seed map for public Rust SDK consumer journeys. Read it
before selecting coverage; a passing entry proves only that entry and its listed
sub-features, not all of Orchest.

## Baseline preconditions

- Follow `../SKILL.md` Launch from the checkout root; keep CONTROL and RUN.
- Use a fresh `/tmp/orchest-verification.*` evidence directory and a successful doctor.
- No credentials or server are needed. Each example seeds its own process-local state.
- Run each feature at most once per evidence directory; fresh runs preserve earlier failures.
- The original four examples and `restart` use a deterministic model boundary.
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
| session | [Persist and resume](session.md) | `AgentRun::start`, `SessionStore::load`, `AgentRun::resume` |
| approval | [Approve risky tools](approval.md) | `ToolRegistry::register`, `Approval::WhenRisky`, `respond_approval` |
| discovery | [Discover deferred tools](discovery.md) | `enable_tool_search`, built-in `search_tools`, discovered Tool execution |
| python | [Execute trusted Python](python.md) | `code_execution_executor`, `BareSubprocessExecutor`, `execute_python` |
| live-provider | [Live provider](live-provider.md) | provider umbrella factory, `AgentRun::start`, streamed text, real tool journal |
| restart | [SQLite process restart](restart.md) | SQLite-backed start, process exit, load, missing-store rejection, `resume_with_input` |
| python-binding | [Installed Python package](python-binding.md) | wheel import, tool decorator, `Agent.run_sync`, `Agent.run_stream` |
| typescript-binding | [Installed TypeScript package](typescript-binding.md) | npm package exports/types, tool handler, `Agent.runSync`, `Agent.runStream` |

The existing `basic_agent_run` example, Python's `run()` alias, MCP connections,
multimodal endpoints, crash recovery, release packaging and other demo routes are
not covered by these entries. One feature's proof does not cover another path.
