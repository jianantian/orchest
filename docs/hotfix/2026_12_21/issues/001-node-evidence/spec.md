# Node evidence argument ownership

## Background

The Node 22.24.0 SDK tests intermittently abort in V8 weak root processing on macOS and Linux. The shipped RC.4 addon calls napi_reference_unref on a Tokio worker in both session entry points. Dropping napi-rs 2.16.17 Reference<T> there also accesses non-atomic reference counting state.

## Goal and scope

Convert the optional JS evidence store into an owned Rust store in the Node callback. Keep model work asynchronous. Preserve start, resume, validation errors and opt-out behavior.

## Acceptance criteria

- [x] Neither async entry point carries a JS store reference into Tokio.
- [x] Exercise both entry points with concurrent rejected calls and forced GC on Node 22.24.0 in CI.
- [x] Verify normal evidence capture, reader behavior, and the complete Node SDK suite.

## Plan

1. Trace the released addon with a worker-only breakpoint on napi_reference_unref.
2. Validate and clone the store during argument conversion in orchest-node. Move only the clone into the run.
3. Compare the same GC workload and debugger probes before and after the change. Run the workspace checks.

## Diagnosis and verification

The two async methods previously received a napi-rs `Reference<NativeEvidenceStore>`. Even an early validation error dropped it on the worker. In napi 2.16.17, `Reference::drop` calls `napi_reference_unref` directly. When the count reaches zero the handle becomes weak. V8 can be moving the young object and updating weak roots at the same time. The separate concurrent case also lets different threads touch the same non-atomic reference count. Both hazards disappear when the callback validates and borrows the wrapper synchronously and clones only the Rust store.

On macOS ARM64 with Node 22.24.0, use the installed RC.4 addon or the matching local build and run:

```sh
node --expose-gc --test js/tests/evidence-gc.test.cjs
```

The test opens a fresh wrapper before each rejection to keep it young. No model request or tool callback is needed. For debugging, run the file directly under LLDB and set `breakpoint set -n napi_reference_unref --thread-name tokio-rt-worker` before launch.

- Original async-run suite passed 24 consecutive runs on RC.4, yet the worker breakpoint fired in the original test. A separate resume probe hit it too.
- On RC.4, running the fresh-wrapper tests separately with `--test-name-pattern=startRun` and `--test-name-pattern=resumeSession` reproduced `Heap::InFromPage(heap_object)` in 4/4 processes per operation. A control opening the same store without passing it as evidence passed 5/5.
- The fixed optimized addon passed all three cases in 20/20 fresh processes, with no worker breakpoint hit in a separate debugger run. The locally packed addon passed the installed SDK suite under forced GC. Node 22.24.0 and 24.21.0 each passed 44 tests with the optional TTS performance test skipped.
