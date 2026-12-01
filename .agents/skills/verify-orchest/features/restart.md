# Recover a SQLite session after process exit

A Rust SDK consumer saves an agent session, exits, then a fresh process recovers
the same conversation and budget from the actual database.

## Sub-features

- `restart-save`: create an empty SQLite store and persist an AgentRun-produced event log.
- `restart-exit`: wait for the saving process to exit before starting recovery.
- `restart-load`: reopen the database and reject resume without host store configuration.
- `restart-resume`: rebuild the host configuration with its store and continue with `AgentRun::resume_with_input`.
- `restart-readback`: check unchanged identity, remembered history, and updated persisted budget.

## How to get to it (user POV)

Enable the `sqlite-session` Cargo feature, use `SqliteSessionStore::open`, and
configure `.session_store(...)`. In a new process rebuild the config with `.session_store(...)`, then await
`AgentRun::resume_with_input(config, input, model, registry)`. The `save` and
`resume` modes of `fixtures/consumer.rs` are distinct invocations of that public path.

## Driving it with control-orchest

Preconditions: `launch --extended`, passing doctor. No provider credential needed.
The drive creates its own empty DB; it does not seed rows or inject hand-made log events.

- **Save/exit/reopen.** Run `"$CONTROL" drive --run "$RUN" --feature restart`.
  `restart-save.exit.json` must report exit zero before `restart-resume.action.json`
  starts. Their identities must show distinct PIDs and the same run ID.
- **Recall.** The restart process receives no nonce in its input or environment;
  the model adapter finds it only in the persisted conversation. Require the
  final result `restored:<original nonce>`, and `missing_store_rejected` before resume.
- **Read back.** Separate read-only SQLite connections run integrity checks and
  read metadata and ordered event rows after each process. The public SessionLog
  projection must match the rows; event sequence is contiguous and the old prefix
  must remain byte-for-byte unchanged. Budget usage and history length must
  increase while the run ID remains unchanged.
- **Proof.** Keep `restart-save.*`, `restart-resume.*`, `restart.before.json`,
  `restart.after.json`, `restart.sqlite`, and `restart.result.json` after cleanup.

## Gotchas

- The model is deterministic at the public ModelAdapter boundary; SQLite, event-log
  serialization, process isolation, and public resume APIs are real.
- This is an orderly exit/restart journey, not SIGKILL, power-loss recovery,
  concurrent writers, or recovery of unserializable tool callbacks/jobs.
- Resume rebuilds host configuration with its store. An unconfigured resume
  must fail with SessionError::NotConfigured; no snapshot compatibility layer is used.
