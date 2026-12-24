# #460 Unified 0.4.0 release

## Background
Three 0.3.1 consumer patterns failed to compile after adding duplex word timing and Ogg ASR. The new voice features warrant a minor release under ADR-0003 and ADR-0004.

## Scope
Keep old Rust and TypeScript call sites valid while exposing opt-in features. Ship all packages from one commit.

## Acceptance criteria
- [x] The public Rust duplex validator returns Result<(), ProtocolError>, consumes capabilities and rejects unsupported ones. The adapters still receive the word flag.
- [x] AsrStreamOptions remains assignable to TranscribeOptions. Streaming accepts Ogg without widening batch input.
- [x] Existing TtsStreamEvent consumers and default streams remain exhaustive. Explicit word requests expose the additional event.
- [x] CI checks the consumer examples. Version guards, package builds, runtime tests and upgrade notes cover 0.4.0.

## Plan
1. Add consumer regressions to provider tests and TypeScript typecheck.
2. Separate internal parsing from validation and opt-in stream types from the existing API.
3. Update manifests, lockfiles, release notes and installation guides. Verify the workspace and SDKs before tagging.
