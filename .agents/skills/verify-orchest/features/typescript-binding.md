# Consume the installed npm package from TypeScript

A TypeScript user installs a locally built package, compiles against its public
types, registers a JavaScript handler, and uses collected, callback, and async Run APIs with a real provider.

## Sub-features

- `typescript-package`: stage the built addon with the real wrapper, pack, and install it offline.
- `typescript-lifecycle`: idle sync/async handlers do not pin Node; streaming returns to JS and delivers callbacks before natural exit.
- `typescript-types`: compile the consumer with strict checking through package exports/types.
- `typescript-sync`: await `Agent.runSync` and inspect its event array.
- `typescript-stream`: call `Agent.runStream` and await its terminal callback.
- `typescript-tool`: cross into the JavaScript handler, write a journal, and read it independently.

- `typescript-async-resume`: use `startRun / resumeSession`, consume async Run events, await `wait` after EOF, and recover the same session in a new process.

## How to get to it (user POV)

Install the npm archive, `import { Agent } from "orchest-sdk"`, call
`registerToolWithHandler`, then `runSync` or `runStream`. `fixtures/binding.ts` is
compiled inside an isolated npm consumer. It does not require the addon directly.

## Driving it with control-orchest

Preconditions: `launch --extended`, passing doctor, Node >=18, repo TypeScript dev
dependencies, successful strict consumer compilation, and real provider configuration.

- **Drive all four entries.** Run `"$CONTROL" drive --run "$RUN" --feature typescript-binding`.
  The generated JavaScript runs `sync`, `stream`, `async`, and `resume` in separate processes and
  empty directories. Package identity must point inside the run's node_modules.
  All paths must show exactly one actual handler call, matching input/result,
  nonce-bearing text chunks, positive usage, and normal run completion.
- **Resume.** The `async` entry creates a SQLite session. `resume` rebuilds the
  agent in a separate process, with no nonce supplied, and recalls the original
  nonce from persisted history. Require the same run ID, new PID, successful
  `Run.wait` after EOF, immutable log prefix and increased recorded budget.
- **Read back.** The handler appends the nonce to `journal.jsonl`; the independent
  readback must contain exactly one matching row. A returned JSON object alone is insufficient.
- **Proof.** Keep `build-node.*`, `pack-node.*`, `install-node.*`, `typecheck-binding.*`,
  `node-package-tests.*`, `packages.json`, `typescript-binding-sync.*`,
  `typescript-binding-stream.*`, `*-async.*`, `*-resume.*`, the retained SQLite database, and the result JSON.

## Gotchas

- `runSync` returns a Promise; `runStream` starts delivery and requires waiting for
  a terminal callback. Returning immediately after starting it does not prove success.
- Consumers must exit naturally after completion. Do not hide referenced idle
  callbacks or a blocking streaming implementation by adding `process.exit()`.
- Missing declarations, type errors, wrapper exports, addon load, callback, or
  provider failures must remain failed evidence.
- The installed main/platform tarballs prove the loader on this host, not release
  builds, registry publishing, or another operating system.
