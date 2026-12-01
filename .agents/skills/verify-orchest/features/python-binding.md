# Consume the installed Python wheel

A Python user installs the freshly built wheel, registers a Python function as
a tool, and runs the agent through collected and callback event APIs against a real provider.

## Sub-features

- `python-package`: build with maturin, install into an isolated venv, import public `orchest`.
- `python-sync`: call `Agent.run_sync` and verify the returned event list.
- `python-stream`: call `Agent.run_stream` and observe events through its callback.
- `python-tool`: cross the FFI boundary into a Python function and read back its journal.

- `python-async-resume`: use `start_run / resume_session`, consume async Run events, await `wait` after EOF, and recover the same session in a new process.

## How to get to it (user POV)

Install the wheel, `from orchest import Agent`, register the function with `agent.register_tool(..., effects=["write_workspace"])`, then
call `run_sync` or `run_stream`. `fixtures/binding.py` is copied outside the repo
and executed with the run's venv interpreter; it cannot import an unbuilt source package.

## Driving it with control-orchest

Preconditions: `launch --extended`, passing doctor, Python >=3.11, real provider
configuration as described in SKILL.md. The run's wheel install/import must succeed.

- **Drive all four entries.** Run `"$CONTROL" drive --run "$RUN" --feature python-binding`.
  It runs `sync`, `stream`, `async`, and `resume` in separate processes and empty directories.
  Every entry must report an installed module path in the run's venv, execute exactly one
  Python `record_probe` callback, return matching tool results, report streamed
  text containing the nonce and positive usage, and complete normally.
- **Resume.** The `async` entry creates a SQLite session. `resume` rebuilds the
  agent in a separate process, with no nonce supplied, and recalls the original
  nonce from persisted history. Require the same run ID, new PID, successful
  `Run.wait` after EOF, immutable log prefix and increased recorded budget.
- **Read back.** Each callback appends a real JSON line. After the process exits,
  the harness requires exactly one row with the expected nonce; no internal setter
  or synthetic event substitutes for the Python callback.
- **Proof.** Keep `build-wheel.*`, `install-wheel.*`, `import-wheel.*`, `packages.json`,
  `python-package-tests.*`, `python-binding-sync.*`, `python-binding-stream.*`,
  `python-binding-async.*`, `python-binding-resume.*`, `python-binding.sqlite`,
  and `python-binding.result.json`.

## Gotchas

- A source-tree import or an old globally installed extension does not prove this wheel.
- `run()` currently aliases the collected-event API and is not separately driven;
  the callback API here is `run_stream`, not iteration over a pre-collected list.
- Missing provider/Python preconditions fail; do not switch to the basic example's mock server.
- This local debug wheel run does not prove release wheels, ABI compatibility across
  Python versions, other platforms, or PyPI installation.
