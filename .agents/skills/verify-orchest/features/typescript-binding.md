# Consume the installed npm package from TypeScript

A TypeScript user installs a locally built package, compiles against its public
types, registers a JavaScript handler, and uses both event delivery APIs with a real provider.

## Sub-features

- `typescript-package`: stage the built addon with the real wrapper, pack, and install it offline.
- `typescript-lifecycle`: idle sync/async handlers do not pin Node; streaming returns to JS and delivers callbacks before natural exit.
- `typescript-types`: compile the consumer with strict checking through package exports/types.
- `typescript-sync`: await `Agent.runSync` and inspect its event array.
- `typescript-stream`: call `Agent.runStream` and await its terminal callback.
- `typescript-tool`: cross into the JavaScript handler, write a journal, and read it independently.

## How to get to it (user POV)

Install the npm archive, `import { Agent } from "@orchest/sdk"`, call
`registerToolWithHandler`, then `runSync` or `runStream`. `fixtures/binding.ts` is
compiled inside an isolated npm consumer. It does not require the addon directly.

## Driving it with control-orchest

Preconditions: `launch --extended`, passing doctor, Node >=18, repo TypeScript dev
dependencies, successful strict consumer compilation, and real provider configuration.

- **Drive both APIs.** Run `"$CONTROL" drive --run "$RUN" --feature typescript-binding`.
  The generated JavaScript runs `sync` and `stream` in separate processes and
  empty directories. Package identity must point inside the run's node_modules.
  Both paths must show exactly one actual handler call, matching input/result,
  nonce-bearing text chunks, positive usage, and normal run completion.
- **Read back.** The handler appends the nonce to `journal.jsonl`; the independent
  readback must contain exactly one matching row. A returned JSON object alone is insufficient.
- **Proof.** Keep `build-node.*`, `pack-node.*`, `install-node.*`, `typecheck-binding.*`,
  `node-package-tests.*`, `packages.json`, `typescript-binding-sync.*`,
  `typescript-binding-stream.*`, and the result JSON.

## Gotchas

- `runSync` returns a Promise; `runStream` starts delivery and requires waiting for
  a terminal callback. Returning immediately after starting it does not prove success.
- Consumers must exit naturally after completion. Do not hide referenced idle
  callbacks or a blocking streaming implementation by adding `process.exit()`.
- Missing declarations, type errors, wrapper exports, addon load, callback, or
  provider failures must remain failed evidence.
- The staged debug addon and local tarball do not prove release packages, platform
  dispatch packages, registry publishing, or another operating system.
