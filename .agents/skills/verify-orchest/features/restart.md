# Recover a SQLite session after process exit

A Rust SDK consumer saves an agent session, exits, then a fresh process recovers
the same conversation and budget from the actual database.

## Sub-features

- `restart-save`: create an empty SQLite store and persist an AgentRun-produced snapshot.
- `restart-exit`: wait for the saving process to exit before starting recovery.
- `restart-load`: reopen the database and reject resume without reattaching the store.
- `restart-resume`: reattach the store and continue with `AgentRun::resume_with_input`.
- `restart-readback`: check unchanged identity, remembered history, and updated persisted budget.

## How to get to it (user POV)

Enable the `sqlite-session` Cargo feature, use `SqliteSessionStore::open`, and
configure `.session_store(...)`. In a new process load the snapshot, call
`.with_session_store(...)`, and resume with a follow-up input. The `save` and
`resume` modes of `fixtures/consumer.rs` are distinct invocations of that public path.

## Driving it with control-orchest

Preconditions: `launch --extended`, passing doctor. No provider credential needed.
The drive creates its own empty DB; it does not seed rows or deserialize a hand-made snapshot.

- **Save/exit/reopen.** Run `"$CONTROL" drive --run "$RUN" --feature restart`.
  `restart-save.exit.json` must report exit zero before `restart-resume.action.json`
  starts. Their identities must show distinct PIDs and the same run ID.
- **Recall.** The restart process receives no nonce in its input or environment;
  the model adapter finds it only in the persisted conversation. Require the
  final result `restored:<original nonce>`, and `missing_store_rejected` before resume.
- **Read back.** Separate read-only SQLite connections run integrity checks and
  read the saved row after each process. Budget usage and history length must
  increase while the run ID remains unchanged.
- **Proof.** Keep `restart-save.*`, `restart-resume.*`, `restart.before.json`,
  `restart.after.json`, `restart.sqlite`, and `restart.result.json` after cleanup.

## Gotchas

- The model is deterministic at the public ModelAdapter boundary; SQLite, snapshot
  serialization, process isolation, and public resume APIs are real.
- This is an orderly exit/restart journey, not SIGKILL, power-loss recovery,
  concurrent writers, or recovery of unserializable tool callbacks/jobs.
- Resume must reattach the store; accepting the detached snapshot is a failure.
