# SDK Changelog

All notable changes to the Python package `orchest-py` and the npm package
`orchest-sdk` are documented in this file. The Rust crates have their own
[CHANGELOG.md](CHANGELOG.md).

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Starting with 0.3.0, the SDKs share the Rust workspace version
([ADR-0004](docs/adr/0004-sdk-packaging.md) D6). While the version is 0.x,
minor releases may break the Python or TypeScript API; such changes are
marked **Breaking:**. Each release names the crate version it is built
from.

## [Unreleased]

### Added

- Built-in streaming ASR supports optional startup and finish deadlines and explicit [cancellation](docs/guide/asr-reliability.md) (#566).
- Opt into a content-free ASR latency summary with `orchest_stream.diagnostics` (#567).
- Read optional segment offsets from Aliyun and Volcengine openspeech with `orchest_stream.timing` (#568).

### Fixed

- Aliyun clears abandoned drafts with an empty snapshot and ignores replays of retired sentence IDs (#569).

## [0.11.0]

Built with the Orchest 0.11.0 crates. See the [upgrade guide](docs/releases/0.11.0.md).

### Changed

- Aliyun ASR forwards provider options without enforcing model-specific
  limits. Explicit `options.language_hints` now takes precedence over
  `language`. HTTP and streaming failures preserve the provider's code,
  message and response body in `upstream`. See the [ASR guide](docs/guide/aliyun-asr.md) (#562).

### Added

- Aliyun ASR discovery includes Qwen Audio 3.1 Flash Message for voice input
  and 3.1 Flash for batch transcription. Existing defaults are unchanged (#561).

### Fixed

- Streaming Aliyun and Volcengine transcripts keep stable segment IDs as
  timestamps change (#560).

## [0.10.0]

Built with the Orchest 0.10.0 crates. Python and Node retain their existing tool callbacks. Explicit completion after tool delivery is available to Rust tools only. See the [upgrade guide](docs/releases/0.10.0.md).

## [0.9.0]

Built with the Orchest 0.9.0 crates. See the [upgrade guide](docs/releases/0.9.0.md). [Host feedback](docs/guide/feedback.md) is opt-in and runs outside the installed packages.

### Added

- Optional [failure diagnostics](docs/guide/host-diagnostics.md) on `model_retry` and `run_failed`, including the root result from `wait()`. No diagnostic is required for older or unrelated events.
- Rejected tool batches report the category, zero-based call index, exposed tool name and safe schema path when known. The execution flag applies to that batch only.

## [0.8.0]

Built with the Orchest 0.8.0 crates. See the [migration guide](docs/releases/0.8.0.md).

### Added

- Python `read_results` and Node `readResults` read confirmed Session outcomes in an instance-bound sequence range. See [committed results](docs/guide/committed-results.md). The optional ATIF writer is available in Rust only.

## [0.7.0]

Built with the Orchest 0.7.0 crates. See the [0.7.0 migration guide](docs/releases/0.7.0.md).

### Added

- Python Agent accepts result_schema and Node Agent accepts resultSchema. On success the root output is a validated JSON object. Streamed messages remain text. See the [completion guide](docs/guide/run-completion.md).
- The [message preview examples](examples/message-preview/README.md) show how to discard interrupted output and select the final root result.

## [0.6.0]

Built with the Orchest 0.6.0 crates. See the [0.6.0 migration guide](docs/releases/0.6.0.md).

### Added

- Python and Node agents support selected skill names and an opt-in `load_only` skill tool policy. Existing registration defaults are unchanged. (#480)

## [0.5.0]

See the [0.5.0 migration guide](docs/releases/0.5.0.md).

### Fixed

- **Breaking:** Python and TypeScript consumers matching `Run.wait()` exhaustively
  must also handle `request_opened` with kind `durable_tool_approval`. This
  corrects the 0.4.0 declarations. Runtime behavior is unchanged (#472).

### Added

- Python and Node SQLite sessions accept optional `context` grants, verified reads and current resource snapshots. Rebind the grant when resuming. See the [context guide](docs/guide/context-management.md) (#469).

## [0.4.0]

Rust, Python and Node share version 0.4.0. See the [upgrade guide](docs/releases/0.4.0.md).

### Added

- Duplex TTS can emit [native word timestamps](docs/guide/tts-words.md) for Aliyun, Volcengine and MiniMax Speech 2.8 HD and Turbo with `require_capabilities: ["words"]` (#456).

- Volcengine streaming ASR supports the opt-in `seed-asr-realtime-2.0`
  JSON WebSocket API with manual commits, server VAD, word timestamps and
  speaker metadata. The default remains `bigmodel` ([#452](https://github.com/jianantian/orchest/issues/452)).

### Changed

- Aliyun streaming ASR now defaults to `qwen-audio-3.1-asr-flash-streaming`.
  Explicit 3.0 requests and batch recognition are unchanged.

- Aliyun streaming ASR 3.1 and MiniMax Turbo have no built-in price. Missing cost means unknown.

### Fixed

- Release SQLite writer locks when the owning lease ends, preventing spurious
  Busy errors during concurrent process creation ([#458](https://github.com/jianantian/orchest/issues/458)).

- Soniox streaming ASR preserves numeric upstream error codes and messages
  in session errors and pending finalize receipts.

### Compatibility

- Keep the Rust duplex validator result and existing TypeScript ASR options and TTS events compatible with 0.3.1.
  Use `AsrStreamInput` for Ogg streaming and `TtsDuplexEvent` for word-aware consumers.

### Testing

- Added offline replay of live Deepgram and ElevenLabs ASR sessions and
  MiniMax duplex TTS audio and control events.

## [0.3.1]

Built with Rust workspace 0.3.1.

### Fixed

- Volcengine streaming ASR now accepts metadata-only acknowledgements and
  utterances with an omitted zero start time without terminating the stream.

### Testing

- Added offline replay of real Aliyun and Volcengine streaming ASR and duplex
  TTS sessions. Native timing checks cover selected voices. The SDK still
  rejects requests requiring portable TTS word alignment.

## [0.3.0]

Built with Rust workspace 0.3.0. See the [upgrade steps](docs/guide/migration-0.3.0.md), [Python guide](docs/guide/sdk-python.md) and [TypeScript guide](docs/guide/sdk-typescript.md).

- Stream async runs, cancel and reply per run, inspect and resume local SQLite sessions, and opt into authorized evidence queries. Node adds agent and file-writing tools.
- Share stricter stream validation and tool continuation across the three generation protocols. Protocol discovery and native generation controls remain Rust APIs.
- Add voice discovery, usage and TTS. Duplex behavior is fixture-tested. See the migration guide for live-service limits.
- Fix a Node GC crash when starting or resuming a session with evidence enabled (#443). Upgrade from RC.4 or earlier.
- **Breaking:** Upgrade session readers first. Approval reuse requires matching domain, policy and tool revisions. Refresh stale observations before resuming. Invalid model arguments can now fail a whole tool batch before dispatch.

## [0.3.0-rc.5]

Built with Rust workspace 0.3.0-rc.5. Node users who enable session evidence should upgrade from RC.4.

- Fix an intermittent Node.js crash during garbage collection when starting or resuming a session with an EvidenceStore (#443).

## [0.3.0-rc.4]

Built with Rust workspace 0.3.0-rc.4. ELSS Messages uses adaptive thinking for effort-only requests. Python and Node share the stream parsing, tool validation and continuation fixes. The new generation options and native clients are Rust-only in this candidate.

## [0.3.0-rc.3]

Built with Rust workspace 0.3.0-rc.3. Messages preserves streamed reasoning signatures across tool calls. Model protocol discovery and preflight are Rust APIs.

## [0.3.0-rc.2]

Built with Rust workspace 0.3.0-rc.2. Explicit OpenAI Responses model routes support streaming functions with reasoning. Direct Chat now rejects known incompatible combinations before sending the request. The joint preflight and explicit disable control are Rust APIs.

## [0.3.0-rc.1]

Release candidate built from Rust workspace 0.3.0-rc.1. See the [release scope](docs/releases/0.3.0.md).

### Added

- Expose opt-in durable approval, offline decisions and guarded continuation in Rust, Python and Node.

- Recover interrupted tool groups by call ID and preserve work corrections during a durable wait.

- Continue a confirmed approval with fresh permissions and an exclusive, durable dispatch barrier.

- Opt in to durable first approvals. A durable_tool_approval request pauses the run after flush and protects pending work from ordinary resume.

- Accept idempotent offline decisions and cancellations under the session writer lease.

- Include redacted first-dispatch approval status in session inspection.

- Add versioned ApprovalV1 session facts for first-dispatch approval. Upgrade readers before using durable waits.

- Expose reliable_input / reliableInput and independent reliable_input capability discovery in Rust, Python and Node.

- Consume queued follow-ups one at a time after durable success or explicit session resume.

- Apply confirmed corrections after complete tool groups and serialize them with normal completion.

- Reliable runs expose their work origin. Rust RunHandle accepts durable user input during model and tool waits.

- File-backed SQLite supports guarded reliable input snapshots and exclusive deletion.

- Session logs support InputV1 facts. Upgrade readers before consuming these records.

- Inspect an existing SQLite session with Python `inspect_session` or Node
  `inspectSession`. Pass its observation to resume only the inspected prefix.
  Node returns integers above the safe range as decimal strings.

- **Breaking:** On resume, session approvals now require matching domain, policy and tool revisions. A stale observation rejects continuation before dispatch.

- New session starts and handoffs record ExecutionDescribed fingerprints for comparison. Upgrade log readers before reading these events.

- Pass a provider and deployment model directly to transcription and speech
  synthesis. Omitting the model keeps the existing default selection.
  Volcengine streaming recognition requires `bigmodel`. ElevenLabs uses the
  realtime endpoint and maps the existing `scribe-v2-realtime` name to
  `scribe_v2_realtime`. Unknown rates leave cost estimates unset.

- Await `generate` in Python or Node for image, video and music assets.
  Set `provider`, `model`, `output` and `prompt`. Cancelling a Python task or
  aborting a Node signal stops local waiting. The upstream job may continue.
  This in-process API cannot resume an unfetched task.

- Synthesize speech once, stream a complete text, or append text in a duplex
  TTS session. Python returns `bytes` and Node returns `Uint8Array`. Both SDKs
  expose audio context boundaries and voice usage settlement.

- Opt in to local Session evidence per run and page through model-attempt
  metadata from Python and Node.

- Align the Python and Node package versions with the Rust workspace.
- Add pull-based asynchronous agent runs with a bounded event stream, explicit
  cancellation and cleanup, and a final result after event consumption. Each
  Agent instance accepts one active run across its run entry points.
- Answer blocking requests and query capabilities on a specific run. Run calls
  expose machine-readable errors and a complete event union in both SDKs.
- Explicit SQLite Session v2 storage with local single-writer coordination,
  session resume, and the option to append a new user turn on resume.
- Node can register an Agent as a tool and the native write-file tool using
  the same tool contracts as Python.

- Forwarded child events on async runs use the same discriminated shape as
  root events. Session recovery gives reissued approvals fresh IDs and rejects
  late responses to interrupted requests.

### Fixed

- Try bounded compaction before rejecting oversized requests when enabled.
  Explicit context overflow now stops the run with `ContextWindowExceeded`
  before tool dispatch, retry, or supervisor restart.

- Keep compaction hook edits out of the session when summarization fails,
  returns incomplete output, or cannot preserve a complete tool group.

- Check estimated input and configured output allowance together, including
  tool definitions on ordinary requests and the prompt on summary calls.

- Preserve system instructions and pending user corrections during context
  compaction, including when the recent message target is zero. Handoffs
  exclude source-agent system messages from the transferred history.

- Send `max_completion_tokens` on the OpenAI Chat Completions route, including when
  the caller configures a custom URL.

- Report interrupted TTS streams as errors and release idle connections on abort.
  Preserve Volcengine audio encoding and expose recoverable MiniMax duplex errors.

## [0.2.0]

Built from Orchest Rust crates version `2.0.0`.

- First stable release of `orchest-py` on PyPI and `orchest-sdk` on npm.
  Prebuilt packages support Linux x86_64 (glibc), Linux arm64 (glibc), and
  macOS arm64. Python requires 3.11 or later and Node.js requires 18 or later.
- Includes the v2.0 runtime contract, with run cancellation, capability
  discovery, per-request responses, and declared tool effects.
- Breaking changes to ASR options, approval responses, and event delivery
  are documented in the [0.2.0 release candidate notes](https://github.com/jianantian/orchest/blob/sdk-v0.2.0-rc.3/CHANGELOG-SDK.md#020-rc1).

## [0.2.0-rc.3]

Built from Orchest Rust crates version `2.0.0`.

- Publish the main npm package and its platform packages from local tarballs.
- Carries forward the SDK changes listed in the [RC2 changelog](https://github.com/jianantian/orchest/blob/sdk-v0.2.0-rc.2/CHANGELOG-SDK.md#020-rc2).

## [0.2.0-rc.2]

Built from Orchest Rust crates version `2.0.0`.

- Build and test the SDK packages when the target versions of the optional
  npm platform packages have yet to be published.
- Carries forward the SDK changes listed in the [RC1 changelog](https://github.com/jianantian/orchest/blob/sdk-v0.2.0-rc.1/CHANGELOG-SDK.md#020-rc1).

## [0.2.0-rc.1]

Built from Orchest Rust crates version `2.0.0`.

The bindings follow the v2.0 runtime contract
([#349](https://github.com/jianantian/orchest/issues/349)).

### Added

- First published release of `orchest-py` (PyPI) and `orchest-sdk` (npm),
  with prebuilt packages for Linux x86_64, Linux arm64 and macOS arm64
  ([ADR-0004](docs/adr/0004-sdk-packaging.md)).
- `Agent.abort(reason=None, message=None)` / `agent.abort(reason?, message?)`
  cancels the active run (reason `user` by default, or `timeout`, `upstream`,
  `host_disconnected`, `watcher`) and returns whether this call cancelled it.
- `Agent.capabilities()` / `agent.capabilities()` returns what a run of the
  agent supports (resume, preemptive cancel, approval scopes, request kinds,
  parallel tools, delegation, effects, enforcement, lossless events).
- `effects` on tool registration (Python `tool` / `register_tool`, Node
  `registerTool` and handler options): the declared effects (`read`,
  `write_workspace`, `write_outside`, `network`, `credential`, `destructive`,
  `process`), used by permission rules and approval. Without it `side_effect`
  keeps working (`True` means effects unknown).

### Changed

- **Breaking:** ASR accepts separate `provider` and `model` options in both
  one-shot and streaming calls. Streaming callbacks receive typed events
  such as `draft`, `stable` and `turn` distinguished by `kind`.
  On supported models, `finalize()` requests a turn result while keeping the
  stream open. The outcome arrives in a `turn` or `error` event.
  ([#345](https://github.com/jianantian/orchest/issues/345)).
- **Breaking:** the npm package is `orchest-sdk`; it was `@orchest/sdk`
  when built from source.
- **Breaking:** `respond_approval(request_id, approved)` (Python) and
  `respondApproval(requestId, approved)` (Node) are replaced by
  `respond(request_id, payload)` / `respond(requestId, payload)`. `payload` is
  the response: `{"decision": "approve"}`, `{"decision": "deny"}` or
  `{"decision": {"type": "answer", "payload": ...}}`, optionally with
  `"scope": "session"` to remember an approval for the rest of the session.
  An invalid payload raises `ValueError` (Python) or throws (Node).
- **Breaking:** approval events carry `request_id`, `kind` and `payload`;
  answer them by `request_id`. Requests raised by tools arrive as
  `request_opened` with `request.id`.
- **Breaking:** the event stream is lossless: a host that stops reading events
  holds the run back instead of losing events.
- The event unions in `orchest/__init__.pyi` and `types.d.ts` gain
  `message_started`, `message_updated`, `message_ended`, `request_opened`,
  `request_resolved`, `tool_dispatched`, `tool_settled`,
  `permission_decided` and `processes_terminated`, and `run_aborted` carries
  `cancel_reason`.
