# Persist and resume an agent session

An SDK consumer saves an agent's conversation and budget, then resumes the same run.

## Sub-features

- `session-first-run`: complete a first run and append a session event log.
- `session-readback`: project saved history and budget through the public store API.
- `session-resume`: resume the original run ID and persist increased token usage.

## How to get to it (user POV)

Configure `AgentConfig::builder(...).session_store(...)`, call `AgentRun::start`,
read the log with `SessionStore::read`, project `SessionLog::from_events`,
then await `AgentRun::resume_with_input` with rebuilt host config.
The consumer recipe is `examples/rust/resilience/session_persist_resume.rs`,
registered as the Cargo example `session_persist_resume`.

## Driving it with control-orchest

Preconditions: successful Launch and Doctor; fresh in-memory store per process.

- **Start/save/load/resume.** Run `"$CONTROL" drive --run "$RUN" --feature session`.
  Stdout must show `[run1] completed: "Task complete."`, a nonempty log projection,
  `[resume] run_id:`, and `[run2] completed: "Task complete."` in that order.
- **Read back.** The example asserts saved/resumed run IDs equal the first run's ID.
  The helper requires final log token usage to exceed the initial log's
  value. Expect `Done. Session persisted and resumed successfully.` and exit zero.
- **Retain proof.** Read `session.action.json`, `session.stdout.txt`,
  `session.exit.json`, and `session.result.json`; after cleanup they must still exist.

## Gotchas

- InMemorySessionStore demonstrates persistence within one process, not disk or restart durability.
- No snapshot files should be expected; the second public event-log read is the readback.
- A final success message without both completion events or increased usage fails proof.
