# Execute trusted Python through the runtime

An SDK consumer explicitly attaches a script executor and gets a Python subprocess result through a tool event.

## Sub-features

- `python-opt-in`: enable code execution with an explicit executor.
- `python-result`: execute `print(sum([1, 2, 3]))` and observe stdout and exit status.
- `python-complete`: return the tool result to the agent and complete.

## How to get to it (user POV)

Configure `code_execution_executor(Arc::new(BareSubprocessExecutor::new()))`, then
call `AgentRun::start`. See `examples/rust/resilience/code_execution_executor.rs`,
Cargo example `code_execution_executor`.

## Driving it with control-orchest

Preconditions: successful Launch and Doctor; `python3` resolves on PATH.

- **Execute.** Run `"$CONTROL" drive --run "$RUN" --feature python`.
  Require an `execute_python:` tool completion containing stdout `6\n`, subprocess
  `exit_code` zero, empty stderr, and a separate terminal `"done"` line. Exit zero alone is insufficient.
- **Proof.** Preserve `python.action.json`, `python.stdout.txt`, `python.stderr.txt`,
  `python.exit.json`, and `python.result.json`. The result also inventories remaining
  per-drive files before scratch deletion.

## Gotchas

- Missing Python is a failed precondition; do not substitute a hardcoded sum result.
- BareSubprocessExecutor runs real trusted code and provides no sandbox guarantee.
- This journey proves stdout/exit handling, not filesystem mutations, timeouts, or arbitrary code safety.
