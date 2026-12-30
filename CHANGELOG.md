# Changelog

All notable changes to the published Orchest crates are documented in this
file. The crates are released in lockstep under one version (see
[ADR-0003](docs/adr/0003-release-policy.md)).

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
The SemVer promise covers the Supported crates (`orchest`,
`orchest-protocol`, `orchest-provider`, `orchest-storage`). The Internal
crates (`orchest-provider-core`, `orchest-provider-http`,
`orchest-provider-stream`, `orchest-provider-visual`) are not covered,
except for the items `orchest-provider` re-exports.

## [Unreleased]

### Added

- Rust callers can [declare reasoning levels per explicit deployment](docs/guide/model-protocols.md) and inspect the controls sent to Messages and Responses (#555).
- Built-in streaming ASR supports optional startup and finish deadlines and explicit [cancellation](docs/guide/asr-reliability.md) (#566).
- Opt into a content-free ASR latency summary with `orchest_stream.diagnostics` (#567).
- Read optional segment offsets from Aliyun and Volcengine openspeech with `orchest_stream.timing` (#568).

### Fixed

- Aliyun clears abandoned drafts with an empty snapshot and ignores replays of retired sentence IDs (#569).

## [0.11.0]

See the [upgrade guide](docs/releases/0.11.0.md).

### Changed

- Aliyun ASR forwards provider options without enforcing model-specific
  limits. Explicit `options.language_hints` now takes precedence over
  `language`. HTTP and streaming failures preserve the provider's code,
  message and response body in `upstream`. See the [ASR guide](docs/guide/aliyun-asr.md) (#562).

### Added

- Aliyun ASR discovery includes Qwen Audio 3.1 Flash Message for voice input
  and 3.1 Flash for batch transcription. Existing defaults are unchanged (#561).

### Fixed

- Aliyun and Volcengine streaming ASR keep the same segment ID when a
  sentence’s estimated start time changes, so final snapshots replace earlier
  drafts without duplicating transcript prefixes ([#560](https://github.com/jianantian/orchest/issues/560)).

## [0.10.0]

See the [direct upgrade guide](docs/releases/0.10.0.md).

### Added

- Rust tools can opt into [successful completion after a committed tool result](docs/guide/tool-completion.md) with `ToolOutput::Complete { receipt, output }`. The runtime checks the whole batch and preserves the usual root outcome and session records. Ordinary tool results still continue the loop.

## [0.9.0]

See the [upgrade guide](docs/releases/0.9.0.md) for Rust migration, recovery and optional host feedback.

### Added

- [Self-hosted endpoint checks](docs/guide/model-protocols.md) cover direct Messages and Responses binding without discovery.
- [Local feedback examples](docs/guide/feedback.md) reconcile scoped host receipts or runtime observations. The SDK does not start collection or send telemetry.

### Fixed

- Session result reads avoid projecting full message history when no approval ledger is needed. SQLite checks still reject malformed rows outside the requested result range.

### Changed

- **Breaking:** Rust constructors for `RuntimeEvent::ModelRetry`, `RuntimeEvent::RunFailed` and `RunOutcome::Failed` need `diagnostic: None` when no details are available. Add `..` to exhaustive patterns. Old serialized events remain readable.
- Isolated Messages and Responses expose [safe model failure details](docs/guide/host-diagnostics.md) on the adapter, pull stream, retry and root failure. A timeout or HTTP 429 can now reach the existing retry policy with its classification or delay.
- Rejected tool batches report the category, zero-based call index, exposed tool name and safe schema path when known. The execution flag applies to that batch only.

## [0.8.0]

See the [0.8.0 migration guide](docs/releases/0.8.0.md).

### Changed

- Optional Session and evidence storage now use rusqlite 0.39, compatible with SQLx 0.9 using libsqlite3-sys 0.37. Rust hosts pinning older SQLite bindings must align their native dependency. The on-disk schemas are unchanged. SQLite reads past the signed integer range now return no events instead of wrapping to the beginning.

### Added

- The opt-in Rust `atif` feature generates [ATIF v2.0 trajectories](docs/guide/trajectories.md) from confirmed Session prefixes, observations and atomic calls. Hosts can store the JSONL directly or publish a file without overwriting an existing trajectory. Text is withheld by default.
- Rust `session::results::read_results`, Python `read_results` and Node `readResults` return confirmed Session results within an instance-bound event range. See [reading committed results](docs/guide/committed-results.md).

## [0.7.0]

See the [0.7.0 migration guide](docs/releases/0.7.0.md).

### Added

- Rust adapters can call `orchest::run::ModelAttempt::current()` during agent steps and compaction summaries to correlate host admission with optional Session evidence. See the [host diagnostics guide](docs/guide/host-diagnostics.md).
- AgentConfigBuilder::result_schema and RuntimeConfig::result_schema opt in to a locally validated JSON object on EndTurn. Truncation, duplicate keys and validation failures cannot complete the run. Existing text runs and wire-only output schemas keep their behavior. See the [completion guide](docs/guide/run-completion.md).
- orchest_protocol::parse_unique_json rejects duplicate keys at any nesting level.
- The [message preview examples](examples/message-preview/README.md) show how to discard interrupted output and select the final root result.

## [0.6.0]

See the [0.6.0 migration guide](docs/releases/0.6.0.md).

### Added

- Rust hosts can choose `SkillToolPolicy::LoadOnly` with `allowed_skills` to load selected instructions and resources without implicitly registering a general file reader or executable tools. (#480)
- External hosts can run the [SessionStore contract](examples/rust/session-store-contract/README.md)
  and the [redacted diagnostics example](docs/guide/host-diagnostics.md) (#477, #481).

### Fixed

- Skill summaries are omitted when the final tool allowlist excludes `load_skill` (#480).

## [0.5.0]

See the [0.5.0 migration guide](docs/releases/0.5.0.md).

### Added

- Rust hosts can await command readiness, submit a live message or trusted
  instruction with an acceptance ticket, and read the final root outcome
  from a shared handle. See [run controls](docs/guide/run-controls.md) (#474).
- Aliyun Qwen4 Chat supports mode-specific output limits and explicit overrides.

- `orchest_provider::routing::bind_explicit` binds a versioned API root,
  credential and raw model ID to Responses or Messages without model discovery (#466).

- Opt into verified context assembly through `AgentConfig.context`. Reuse complete read results in model requests while retaining original Session events. See the [context guide](docs/guide/context-management.md) (#469).

### Fixed

- RunHandle cancellation returns false after shutdown. Supervised restarts
  clear the preceding result before publishing a root outcome (#474).

- Reject conflicting current context revisions and stale evidence on managed recovery. Recheck grants and evidence deadlines before forwarding model output and accepting a result (#469).

- Agent-as-tool Fork excludes open calls, partial tool groups and parent system instructions. Pass required constraints explicitly in the child input (#467).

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

### Fixed

- Volcengine streaming ASR now accepts metadata-only acknowledgements and
  utterances with an omitted zero start time without terminating the stream.

### Testing

- Added offline replay of real Aliyun and Volcengine streaming ASR and duplex
  TTS sessions. Native timing checks cover selected voices. The SDK still
  rejects requests requiring portable TTS word alignment.

## [0.3.0]

Rust, Python and Node now share version 0.3.0. See the [migration guide and voice verification matrix](docs/guide/migration-0.3.0.md) before upgrading.

- Inspect and resume SQLite sessions, guard approvals, deliver reliable input and opt into per-attempt evidence.
- Discover deployment protocols, preflight capabilities on a single route and preserve that route for a run. Rust adds generation controls and native clients for Chat Completions, Responses and Messages.
- Validate streamed calls and complete tool batches before local or MCP dispatch. Preserve reasoning signatures and assistant phases across tool turns.
- Discover voice capabilities and usage. Duplex TTS for CosyVoice, Volcengine and MiniMax has protocol fixture coverage. Live synthesis, word alignment and recorded ASR fixtures remain incomplete.
- **Breaking:** Update full `RequestOptions` literals with `generation`, handle `ContentBlock::AssistantPhase` and include duplex context in `StreamEvent::AudioDelta`. Duplex startup accepts voice and format and returns a typed input handle.
- **Breaking:** Resume checks approval domain, policy and tool revisions. Upgrade log readers before writers. Tool arguments must satisfy self-contained schemas.

## [0.3.0-rc.5]

This lockstep release accompanies the Node SDK fix for crashes during session evidence collection (#443). The published Rust crates have no API changes.

## [0.3.0-rc.4]

- Validate stream identities, request constraints and the entire tool batch before approval. Tool schemas must be self-contained. Preserve Responses phase per assistant message (#440).
- ELSS Messages sends effort as adaptive thinking by default. Explicit token budgets still request manual thinking (#438).
- Reject conflicting stop reasons, mixed refusals and calls, and unfinished Responses function items before dispatch (#439).
- Validate stream completion, tool arguments and call IDs before local or MCP dispatch. Preserve split UTF-8, refusal, reasoning state and usage across the three generation APIs.
- Add opt-in generation controls and native JSON/SSE clients. See [protocol contracts](docs/guide/protocol-conformance.md) (#435–#437).
- **Breaking:** Rust callers constructing every field of `RequestOptions` must add `generation: None` or use a default update. Handle `ContentBlock::AssistantPhase` in exhaustive matches.

## [0.3.0-rc.3]

Rust applications can discover per-model protocols, preflight exact request requirements and bind a stable route for a run. OpenCode Go shares Chat, Responses and Messages adapters. See the [migration guide](docs/guide/model-protocols.md) (#432).

## [0.3.0-rc.2]

### Added

- Qualify GPT-6 Luna as the primary OpenAI live test model, including Max on Responses and explicit none on Chat with functions.
- Check streaming functions and reasoning together with `reasoning::openai_streaming`. Select `openai/responses/<model>` for streaming functions with exact reasoning. See the [Rust guide](docs/guide/openai-streaming.md) (#430).

### Changed

- Direct OpenAI Chat rejects known incompatible tool and effort combinations before transmission. `ThinkingLevel::Off` still omits the field. Use `ThinkingLevel::Disabled` for explicit `none` on qualified OpenAI models.

## [0.3.0-rc.1]

Release candidate built from Rust workspace 0.3.0-rc.1. See the [release scope](docs/releases/0.3.0.md).

### Added

- Preview exact Chat reasoning controls and wire conversions before sending (#428).

- Discover and stream OpenCode Go Chat models with per-conversation headers (#427).

- Discover DeepSeek models and optional protocol, modality and effort metadata on demand (#426).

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

- Define versioned reliable user submissions scoped to a session instance and work origin.

- Check SessionInspection and ConditionalResume capabilities independently.
  SQLite read-only handles do not advertise resume.

- **Breaking:** On resume, session approvals now require matching domain, policy and tool revisions. A stale observation rejects continuation before dispatch.

- New session starts and handoffs record ExecutionDescribed fingerprints for comparison. Upgrade log readers before reading these events.

- Inspect SQLite and in-memory sessions through SessionReader. New sessions carry a generation ID.

- Report cumulative settlements and flag interrupted steps for reconciliation.

- Fold a Session v2 prefix into a metadata-only Rust SessionInspection report.

- Rust hooks can reduce optional request material in `on_context_overflow`.

- Set and revoke keyed system instructions with `RunHandle::set_instruction`
  and `revoke_instruction`. Applied instructions survive compaction and
  session replay until revoked or handed off to another agent. Readers of
  sessions using these operations must understand `InstructionChanged`.

- Discover ASR and TTS models with provider route and adapter capability details.
  Voice requests can require cataloged capabilities before provider I/O.

- Record typed ASR/TTS usage on Rust results and voice streams, with published
  list-price estimates where the model, route and units match.

- Add Rust duplex TTS with incremental text, contextual audio, Flush,
  cancellation, and orderly closure through the Aliyun, Volcengine, and MiniMax adapters.
- Accept an additional trusted CA for TTS WebSocket endpoints through provider options.

- Add a session-instance-bound, paginated reader for model attempt metadata.

- Add a structured SQLite session writer conflict error for the local SDK
  session lifecycle.

### Changed

- Align the Rust workspace and both SDKs on release candidate `0.3.0-rc.1`.

- **Breaking:** Rust TTS duplex startup takes a voice and audio format and
  returns a typed input handle. Rust constructions of `StreamEvent::AudioDelta`
  supply the optional duplex context.

### Fixed

- Record the end of an in-flight summary attempt when cancellation interrupts
  compaction with Session evidence enabled.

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

- Wait for TTS startup confirmation, report interrupted synthesis as a failure,
  and release idle connections on cancellation. Volcengine reports the actual
  audio encoding, and MiniMax duplex sessions stay open after recoverable errors.

- Give newly opened approval requests fresh opaque IDs after run restart or
  session resume, so a response from an interrupted attempt cannot match the
  new request.

## [0.2.0]

Rust release built from the same Rust source as the published Python and
Node SDKs at `0.2.0`. It includes the runtime contract documented in the
historical `2.0.0` notes below.

### Added

- Optional Rust `session-evidence` support for local model attempt metadata,
  with a separate SQLite database and bounded, non-blocking capture.
- Adapter outcomes, bounded stream observations and confirmed Session event
  references in local model attempt evidence.
- Host-authorized structured adapter input capture and offline reconstruction.
- Compaction summary attempts and provenance for applied context replacements.
- SessionStore point reads, with indexed built-in implementations.

## [2.0.0]

The v2.0 runtime contract ([ADR-0005](docs/adr/0005-host-integration-contract.md)).
Every change marked **Breaking** below is a breaking change to the Supported
crates; there is no compatibility layer or deprecation period.

### Changed

- **Breaking:** session persistence is an append-only event log instead of a
  snapshot ([#331](https://github.com/jianantian/orchest/issues/331)). A run
  records every change to its state as a `SessionEvent` (consecutive `seq`,
  timestamp, tagged `SessionEventKind`: `RunStarted`, `StepStarted`,
  `StepEnded`, `SystemMessage`, `UserMessage`, `AssistantMessage`,
  `ToolDispatched`, `ToolResult`, `Compacted`, `Handoff`, `RunEnded`, `RunFailed`,
  `RunAborted`); the conversation, step and budget are a `SessionProjection`
  of that log, and the projected history now ends with the final answer.
  `SessionStore` is now `put_meta` / `get_meta` / `append` / `read(from_seq)`
  / `flush` / `delete` / `list`, with session metadata (`SessionMeta`,
  schema `"2"`) stored apart from the events. `InMemorySessionStore` and
  `SqliteSessionStore` implement it; the SQLite tables are `session_meta` and
  `session_events` keyed by `(session_id, seq)`. A fresh run on a session
  that already holds events fails with `SessionError::AlreadyExists`.
- **Breaking:** `AgentRun::resume(config, model, registry)` and
  `AgentRun::resume_with_input(config, input, model, registry)` are `async`,
  read the log named by `config.session_store` / `config.session_id`, and
  return `SessionError` (`NotConfigured`, `NotFound`, store errors). The host
  supplies the config again; nothing but the log is restored.
- **Breaking:** approvals go through a blocking request channel
  ([#334](https://github.com/jianantian/orchest/issues/334)). Every request
  has a `RequestId` (`"{run_id}/{n}"`), a host-defined `RequestKind`
  (Orchest raises `tool_approval` and `retry_approval`), a JSON payload and a
  `RequestTarget`. `RunHandle::respond_approval(run_id, bool)` is replaced by
  `RunHandle::respond(&RequestId, RequestResponse)` (approve, deny, or answer
  with a payload, plus optional session rules), `RunHandle::withdraw`,
  `RunHandle::pending_requests` and `RunHandle::request`; one `RequestBus`
  (formerly `ApprovalBus`, also `ToolContext::request_bus`) serves the whole
  run tree, so child-run requests are answered by id from the root handle.
  `ApprovalRequested` carries `request_id`, `kind` and `payload`;
  `ApprovalGranted` / `ApprovalDenied` carry `request_id`. The Python and
  Node `respond_approval` / `respondApproval` take the request id instead of
  the run id.
- **Breaking:** a request that is not answered within
  `RuntimeConfig::request_timeout` (default one hour) fails closed: the tool
  call gets an error result with code `APPROVAL_TIMEOUT` and the run goes on,
  instead of the run failing. A withdrawn request gives `APPROVAL_WITHDRAWN`,
  and requests still pending when the run stops resolve as cancelled.
- **Breaking:** `ToolMetadata::side_effect: bool` is replaced by
  `ToolMetadata::effects: ToolEffects`, a set of `ToolEffect`s (`Read`,
  `WriteWorkspace`, `WriteOutside`, `Network`, `Credential`, `Destructive`,
  `Process`) or unknown ([#335](https://github.com/jianantian/orchest/issues/335)).
  Unknown is the default and counts as having side effects, so an undeclared
  tool asks under `Approval::WhenRisky`. Serialized as a list, or `null` when
  unknown. Built-in tools declare their effects (skill script tools
  `Process`, `write_file` `WriteWorkspace` + `WriteOutside`, code execution
  unknown, `read_file` and `load_skill` `Read`).
- **Breaking:** `RuntimeConfig::should_approve` is replaced by the single
  permission decision point `RuntimeConfig::decide(call, metadata, grants)`,
  which returns `PermissionDecision::{Allow, Ask, Deny}` with its
  `DecisionBasis`; every tool call goes through it.
- **Breaking:** MCP tools use `Approval::WhenRisky` with effects from the
  server's `annotations` (`readOnlyHint` → `Read`, plus `Network` with
  `openWorldHint`; otherwise unknown) instead of bypassing approval with
  `Approval::Never`. `McpToolDef` carries `annotations`.
- **Breaking:** cancellation takes effect inside a step
  ([#336](https://github.com/jianantian/orchest/issues/336)). A run shares a
  `CancelToken` with its handle and its delegated children (as child tokens);
  `RunHandle::cancel(Cancellation)` / `ChildRunHandle::cancel` set it at once
  and are idempotent (the first reason wins, `RunHandle::cancellation()`
  reports it). The in-flight model call, compaction call, retry waits and
  async-job polling are dropped, a pending approval resolves as `Cancelled`
  immediately, interruptible tool calls are dropped, and no tool call is
  dispatched afterwards; a non-interruptible call finishes and its result is
  recorded. Model calls are interrupted by dropping the `ChatModel::complete`
  future, so the provider trait is unchanged. `RuntimeEvent::RunAborted` and
  `SessionEventKind::RunAborted` carry `cancel_reason: Option<CancelReason>`
  (`User`, `Timeout`, `Upstream`, `HostDisconnected`, `Watcher`; unset when
  the supervisor gives up on a crashed worker). `ToolContext` carries
  `cancel`. A cancelled run is never restarted by the supervisor.

- **Breaking:** the primary event receiver is lossless
  ([#338](https://github.com/jianantian/orchest/issues/338)). Delivery waits
  for channel capacity instead of dropping an event after
  `EVENT_DELIVERY_TIMEOUT` (removed), so a receiver that is not drained holds
  the run back. The primary no longer gets `EventsDropped { subscriber_id: 0 }`;
  secondary subscribers keep their lossy `try_send` semantics and
  `EventsDropped` signals.

### Added

- Session checkpoints and a resume boundary
  ([#332](https://github.com/jianantian/orchest/issues/332)). A run appends
  and `flush`es its session log at the start of each step (before the model
  request), at the end of each step, at run termination (completed, failed or
  aborted), and before dispatching a tool with side effects, after recording a
  `ToolDispatched` marker. `CheckpointPolicy::EveryTool`
  (`AgentConfigBuilder::checkpoint_policy`, `AgentConfig::checkpoint_policy`)
  also flushes before every other dispatch and after every tool result; the
  policy is stored in `SessionMeta::checkpoint_policy`. On resume the store is
  flushed before the first write, and a step left open is closed: each tool
  call it requested without a result gets an error result
  (`TOOL_OUTCOME_UNKNOWN` if dispatched, `TOOL_NOT_STARTED` if not), the step
  is recorded as `SessionEventKind::StepInterrupted`, and it runs again under
  the same step number with the budget of the last completed step. No tool
  call is run again.
- In-flight tool ledger
  ([#333](https://github.com/jianantian/orchest/issues/333)). Before a tool
  runs, the log records `SessionEventKind::ToolDispatched { tool_use_id,
  tool_name, args_summary }`; `args_summary` (`session::summarize_args`)
  keeps the input's keys and value types but no values, so credentials stay
  out of the log. A `ToolResult` settles the call.
  `SessionLog::dispatched_but_unsettled()` / `SessionProjection::unsettled`
  list calls dispatched without a result. Calls a crash or cancellation left
  without a result are closed with an error tool result carrying one of the
  stable codes `tool::TOOL_OUTCOME_UNKNOWN` (dispatched, effect unknown),
  `tool::TOOL_NOT_STARTED` (crash before dispatch) or
  `tool::TOOL_ABORTED_BEFORE_DISPATCH` (cancelled before dispatch), and a
  `next_step` telling the model to check external state before repeating a
  call that may have taken effect. Settled calls produce no closure.
- `RuntimeEvent::RequestResolved { request_id, kind, resolution }` reports how
  each request ended (`Responded`, `Withdrawn`, `TimedOut`, `Cancelled`), and
  the session log records `RequestOpened` / `RequestResolved`, so
  `SessionProjection::pending` lists the requests open at a crash
  ([#334](https://github.com/jianantian/orchest/issues/334)).
- Host permission rules ([#335](https://github.com/jianantian/orchest/issues/335)):
  `PermissionPolicy` (`AgentConfigBuilder::permissions`,
  `RuntimeConfig::permissions`) holds `PermissionRule`s that allow, ask or deny
  by tool-name, command and path globs and by effects; the last matching rule
  wins, `PermissionPolicy::unmatched` sets the action for unmatched calls, and
  relative paths resolve against `PermissionPolicy::workspace`. Allow rules
  require every command of a chain and every path to match. Denied calls get a
  `PERMISSION_DENIED` tool result. `Tool::permission_subject` lets a tool name
  its commands and paths. `RuntimeEvent::PermissionDecided` reports each
  decision.
- Approval scope: `RequestResponse::for_session()` (`ApprovalScope::Session`)
  remembers an approval for the same tool and input (`tool::grant_key`) for
  the rest of the session, recorded as `SessionEventKind::PermissionGranted`
  and projected into `SessionProjection::session_grants`. One-time approvals
  (the default) are not remembered; a session grant never overrides a deny.
- Enforcement facts: `ExecutionBackend` (`AgentConfigBuilder::execution_backend`)
  lets a host declare the isolation it runs tools in, `ScriptExecutor::enforcement`
  reports code-execution isolation, and `RuntimeConfig::enforcement()` returns
  `EnforcementFacts` (`Hard` / `Soft` / `None` for isolation, the permission
  gate, code execution and read-only). Read-only is `Hard` only with a hard
  backend.
- Tool interruptibility ([#336](https://github.com/jianantian/orchest/issues/336)):
  `Tool::interruptible()` (default: true for tools without side effects),
  overridable per tool with `AgentConfigBuilder::interruptible` /
  `RuntimeConfig::interruptible`.
- Process termination backend: `ProcessTerminator`
  (`AgentConfigBuilder::process_terminator`) is called once on cancellation,
  best effort with a 5 s limit, and its outcome is reported as
  `RuntimeEvent::ProcessesTerminated { terminated, error }`. An async job
  abandoned by a cancellation gets the result code `ASYNC_JOB_ABANDONED`.
- Message lifecycle events ([#337](https://github.com/jianantian/orchest/issues/337)):
  each model call is an assistant message with an id, reported as
  `RuntimeEvent::MessageStarted { message_id, step }`,
  `MessageUpdated { message_id, delta }` and
  `MessageEnded { message_id, content, stop_reason }`. `MessageDelta` keeps
  `Text`, `Thinking` and `ToolUseArgs` apart. `ModelStreamChunk` stays.
- Request and ledger events: `RuntimeEvent::RequestOpened { request }` for
  every blocking request (approvals included), and `ToolDispatched` /
  `ToolSettled { is_error, error_code }` mirroring the session log's tool
  ledger.
- Host-defined requests: `ToolContext::request(tool_name, kind, payload,
  timeout)` lets a tool block on a question of its own kind, answered with the
  same `RunHandle::respond` (`RequestResponse::answer(payload)`).
- Capability probe: `RunHandle::capabilities()` / `AgentConfig::capabilities()`
  return `Capabilities` derived from the config (resume, preemptive cancel,
  approval scopes, request kinds, parallel tools, delegation, effects,
  enforcement, lossless delivery); `Capabilities::require` returns a
  `NotSupported` error for a missing `Capability`.
- Event delivery: `RuntimeConfig::event_channel_capacity` /
  `AgentConfigBuilder::event_channel_capacity` (default
  `DEFAULT_EVENT_CHANNEL_CAPACITY`, 1024), `RunHandle::event_delivery_stats()`
  (`EventDeliveryStats`: waits, longest and total wait, high watermark, sink
  errors) and the metrics `orchest_event_backpressure_waits_total`,
  `orchest_event_backpressure_wait_seconds` and
  `orchest_event_channel_occupancy`. `DurableEventSink`
  (`AgentConfigBuilder::event_sink`) receives every primary event with its
  sequence number before the host does and is flushed after ledger and
  terminal events. `Capabilities::lossless_events` is now `true`.
- `docs/guide/events.md`: every event, and the split between the session log
  (execution state) and the event stream (observation).

### Removed

- **Breaking:** `SessionSnapshot`, `SessionPersistenceHook`,
  `Hook::persistence_session_id` and `ConfigError::SessionStoreMissing`
  ([#331](https://github.com/jianantian/orchest/issues/331)).

## [1.2.0]

The streaming ASR event changes under *Changed* would normally need a major
version; they ship in 1.2.0 under a one-off exception
([ADR-0003 D4](docs/adr/0003-release-policy.md#exception-streaming-asr-events-in-120-amended-2026-10-29)).

### Added

- `SessionInput::Finalize`: asks a streaming session to finalize what it has
  heard so far and, where it can, follow with a Turn
  (`LifecycleEvent::EndOfSpeech`), without closing the session (ADR-0006).
  Each `Finalize` gets exactly one result on the event stream: a Turn, or a
  non-fatal `StreamEvent::Error` whose `diagnostic_metadata.operation` is
  `"finalize"` (`ErrorCode::UnsupportedOption` from a dialect without a native
  finalize); sending it only means it was queued. The omni
  `RealtimeSession::send` returns that error directly. The `SegmentRef` and
  `EndOfSpeech` docs now state the Draft / Stable / Turn contract: Stable may be
  `Append` or `Snapshot`, and a Turn carries the `segment_id` of the Stable it
  ends ([#342](https://github.com/jianantian/orchest/issues/342)).
- Streaming ASR: Deepgram, ElevenLabs and Soniox honour `SessionInput::Finalize`
  with their native control (Deepgram `Finalize`, ElevenLabs manual commit,
  Soniox manual finalization) and keep the session open, answering a
  `Finalize` left unanswered for 10 s with a non-fatal finalize `Timeout`
  error. Only the dialect's own finalize answer settles a `Finalize`
  (Deepgram `from_finalize`, including its untyped acknowledgement; Soniox
  `<fin>`; the ElevenLabs commit), so an ordinary endpoint Turn never does,
  and an answer arriving after the timeout adds no second segment-less Turn
  and never settles a later `Finalize`. An upstream error while a `Finalize`
  is pending answers it with a non-fatal finalize error first, then ends the
  session with the fatal error (the upstreams close the socket); a session
  the upstream closes first answers it with a non-fatal finalize
  `ProviderStreamError` before `SessionClosed`. Deepgram and Soniox also end
  Stable text still waiting for a Turn when the upstream closes, and Soniox
  now emits `SessionClosed` on a close without `finished`. aliyun and volcengine answer
  `UnsupportedOption`. ElevenLabs now recognizes every documented error
  message type (`commit_throttled`, `rate_limited`, …) instead of ignoring
  the ones it did not list, and Deepgram, ElevenLabs and Soniox errors keep
  the upstream error code in `ProtocolError.upstream` (the SDK `error` event
  carries it as `upstream`). Each streaming ASR descriptor
  declares this as `CapabilityExt::Asr({"client_finalize": bool})`
  ([#343](https://github.com/jianantian/orchest/issues/343)).
- Vercel AI Gateway provider (`vercel/<vendor>/<model>`, e.g.
  `vercel/openai/gpt-5.4`) for chat, over the gateway's OpenAI-compatible
  endpoint with the same `reasoning` dialect as OpenRouter; the key is read
  from `AI_GATEWAY_API_KEY`. The decision catalog adds `vercel/typesafe-ai/jev`
  on Vercel's TypeSafe-compatible Decisions API; the OpenRouter decision
  adapter now serves both deployments
  ([#346](https://github.com/jianantian/orchest/issues/346)).
- Fireworks AI provider for chat. `fireworks/<name>` targets the
  Fireworks-hosted `accounts/fireworks/models/<name>`, and a full
  `fireworks/accounts/<account>/models/<name>` id is passed through. Thinking
  lowers to `reasoning_effort` (`low` / `medium` / `high`) and
  `reasoning_content` streams back as thinking; the key is read from
  `FIREWORKS_API_KEY` ([#347](https://github.com/jianantian/orchest/issues/347)).
- Streaming ASR contract tests: every dialect's session loop replays a
  WebSocket fixture (`orchest-provider-stream` `fixture` module, JSON Lines)
  offline, and one assertion set checks Draft / Stable / Turn / Finalize
  behaviour (ADR-0006). The `record-fixtures` feature and
  `scripts/record-asr-fixture.sh` record a live session in the same format,
  keeping frame kinds but no audio, keys or uplink payloads
  ([#344](https://github.com/jianantian/orchest/issues/344)).

### Changed

- Streaming ASR: every dialect now emits a Turn (`EndOfSpeech`) that carries
  the `segment_id` of the Stable it ends. ElevenLabs, aliyun and volcengine
  synthesize it after each committed segment; Deepgram appends every
  `is_final` piece of an utterance to one `final{n}` segment (an `Append`
  Stable instead of a `Snapshot`; interims go to `tail{n}`, replacing the
  per-`start` `seg{ms}` ids) and ends it with the first of `speech_final`,
  `UtteranceEnd` or a `from_finalize` result. Deepgram sessions now request
  `vad_events=true` and `utterance_end_ms=1000`, which `UtteranceEnd` needs,
  and `endpointing=300` instead of the 10 ms default; Soniox maps its `<end>` / `<fin>` tokens (endpoint
  detection is now on by default) and numbers segments per Turn
  (`final{n}` / `tail{n}`) instead of the fixed `final` / `tail`. The marker
  tokens no longer leak into the transcript text. The end of a session is now
  `LifecycleEvent::SessionClosed` instead of a segment-less `EndOfSpeech`
  ([#343](https://github.com/jianantian/orchest/issues/343)).
- Python / Node `transcribe` with only `provider` picks that provider's
  default one-shot model and never a streaming one; `start_asr_stream` picks
  only streaming models. A provider with only the other kind fails with
  `UnsupportedOperation` naming the API to use. With neither `provider` nor
  `model`, `start_asr_stream` now uses aliyun's catalog default streaming
  model (`qwen-audio-3.0-asr-flash-streaming`), the same as
  `provider="aliyun"` alone. The ASR
  stream's `finalize()`
  raises `unsupported_option` without sending when the model does not support
  it and raises once the session is finishing or closed; otherwise it returns
  on submission, and a later rejection arrives as a non-fatal `error` event
  with `operation: "finalize"`. Volcengine's default key
  variable is `VOLCENGINE_ASR_API_KEY`
  ([#345](https://github.com/jianantian/orchest/issues/345)).

### Deprecated

- aliyun: the `aliyun/fun-asr-realtime` streaming ASR row, which aliyun is
  retiring (aliyun support, relayed by the maintainer on 2026-10-29; no
  public announcement yet). Its recognition quality on the Singapore
  (`dashscope-intl`) endpoint is also poor, so it is not recommended there.
  It stays resolvable by id for 1.x but is now
  `ModelStatus::Deprecated`, hidden from default discovery, and no longer
  aliyun's default streaming model:
  `Registry::asr().provider("aliyun")` and the aliyun dialect's empty-model
  fallback now pick `qwen-audio-3.0-asr-flash-streaming`.

## [1.1.0]

### Added

- DeepSeek: `deepseek/deepseek-flash` accepts image input. `ContentBlock::Image`
  in user messages is sent as OpenAI Chat `image_url` content parts (`Url`
  as-is, `Base64` as a `data:` URL, `detail` forwarded), and the catalog row
  declares `Modality::Image`, so `Registry::chat().accepts([Modality::Image])`
  can select it. The unlisted legacy name `deepseek-v4-flash-vision-exp`
  behaves the same. For a DeepSeek model without image input
  (`deepseek-v4-pro`, and the deprecated `deepseek-v4-flash` row), a
  `CompatibilityPolicy::Strict` request carrying an image fails before it is
  sent with the `ModelError` code `unsupported_image_input`; under `Coerce`
  the image is dropped and recorded as a `content_block` `OptionAdjustment`.
  Other Chat providers keep dropping images as before
  ([#319](https://github.com/jianantian/orchest/issues/319)).

### Changed

- DeepSeek: the static catalog adds `deepseek/deepseek-flash`
  (DeepSeek-V4.1-Flash) and updates `deepseek/deepseek-v4-pro` to the current
  1M context / 384K output limits and peak-hour CNY pricing. Thinking efforts
  now lower to the official `low` / `high` / `max` (`Minimal`/`Low` → `low`,
  `Medium`/`High` → `high`, `XHigh`/`Max` → `max`)
  ([#318](https://github.com/jianantian/orchest/issues/318)).
- DeepSeek: `deepseek-chat` / `deepseek-reasoner`, which DeepSeek discontinued
  on 2026-07-24, are no longer recognized by name as thinking-capable
  1M-context models and get the unknown-model defaults. They were never
  catalog rows ([#318](https://github.com/jianantian/orchest/issues/318)).

### Deprecated

- DeepSeek: the `deepseek/deepseek-v4-flash` catalog row. DeepSeek routes the
  name to V4.1 Flash, so it stays resolvable for 1.x (identity picks,
  `find_model`) with its 1.0.0 capabilities (text input only) and current
  pricing, but it is now `ModelStatus::Deprecated` and hidden from default
  `list_models` discovery. Use `deepseek/deepseek-flash`, which also accepts
  images ([#318](https://github.com/jianantian/orchest/issues/318)).

## [1.0.0]

First public release on crates.io. The pre-1.0 development history (v0.1
through v0.17 plus hotfixes) is recorded in the
[iteration roadmap](docs/iteration/roadmap.md) and in `docs/archive/`, not
in this file.

### Added

#### `orchest`: agent runtime

- Agent loop with a streaming `RuntimeEvent` stream covering model output,
  tool calls, and run completion or failure. Failures carry a structured
  `RunFailureKind`, and completion carries a `stop_reason`.
- `Tool` trait and `ToolRegistry`, with optional parallel tool execution,
  draft/commit approval for risky side effects, and deferred tool
  discovery.
- MCP client over stdio and HTTP. MCP tools go through the same `Tool` trait
  as in-process tools.
- Skills: `SKILL.md` packages compatible with the Agent Skills standard,
  with zero-configuration progressive disclosure through a built-in
  `load_skill` tool.
- Composition: Agent-as-Tool sub-agents with an output-format contract, and
  handoffs with input filters. `ContextMode::Fresh` / `Fork` controls how a
  child starts.
- Supervised delegation: multi-subscriber event streams, attached watchers
  (including `LlmWatcher`) with deterministic multi-watcher arbitration,
  steering and message injection, delegated child run control, and restart
  after run-level failure.
- Safety: `ApprovalMode`, a four-layer guardrail framework, and hooks that
  can log, modify or abort.
- Resilience: LLM retry with `RetryPolicy::recommended()`, loop detection,
  a repeated-failure threshold, budget guard, context compaction and a
  structured `ToolError`.
- Session persistence and resume through `SessionStore`. The
  `sqlite-session` feature adds a SQLite store.
- Code execution through an injectable `ScriptExecutor`.
- Atomic `complete()` for single-turn calls without starting an agent run.
- Observability through `tracing` spans and `metrics`.

#### `orchest-protocol`: shared protocol

- Content model (`ContentBlock`) with multimodal input.
- Capability traits: `ChatModel`, `Asr`, `Tts`, `VoiceManager`,
  `RealtimeSession`, `GenTask`, `Decision`.
- Unified `StreamEvent`, `CapabilityDescriptor` and `ProtocolError`.

#### `orchest-provider`: provider registry

- `Registry` with selection by capability query or identity pick, catalog
  discovery (`list_models`, `find_model`) and custom provider registration
  through `Registry::register_*`.
- Features select the compiled weight tier: `http`, `stream`, `visual`, and
  the capability aliases `llm`, `decision`, `asr`, `tts`, `realtime`, `gen`.
  `llm` pulls in no WebSocket or signing dependencies.
- LLM chat: Anthropic, OpenAI, DeepSeek, OpenRouter, Volcengine Ark and
  Minimax, addressed with the `provider/[protocol/]model` syntax.
- Speech: one-shot and streaming ASR (Volcengine, Aliyun, Deepgram,
  ElevenLabs Scribe, Soniox, AssemblyAI, Speechmatics), TTS (Volcengine,
  Aliyun, Minimax) and Volcengine realtime omni sessions.
- Image, video and music generation through `GenTask` providers.
- Typed `Decision` requests, with OpenRouter as the first adapter.
- `testing` feature with deterministic `FakeAsr` / `FakeTts`.

#### `orchest-storage`: object storage

- `ObjectStore` trait with put, get, idempotent delete, presigned GET URLs
  and public URLs. It is backed by Aliyun OSS (V1 signature) and Tencent
  COS (V5 signature), and `create_object_store` picks the dialect.

## [1.0.0-rc.1]

Release candidate for 1.0.0, with the same feature set as the 1.0.0 entry
in [CHANGELOG.md](CHANGELOG.md#100). Published so crates.io users can try
the lockstep crates before the final release.

[Unreleased]: https://github.com/jianantian/orchest/compare/v0.11.0...HEAD
[0.11.0]: https://github.com/jianantian/orchest/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/jianantian/orchest/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/jianantian/orchest/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/jianantian/orchest/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/jianantian/orchest/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/jianantian/orchest/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/jianantian/orchest/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/jianantian/orchest/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/jianantian/orchest/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/jianantian/orchest/compare/v0.2.0...v0.3.0
[0.3.0-rc.5]: https://github.com/jianantian/orchest/compare/v0.3.0-rc.4...v0.3.0-rc.5
[0.3.0-rc.4]: https://github.com/jianantian/orchest/compare/v0.3.0-rc.3...v0.3.0-rc.4
[0.3.0-rc.3]: https://github.com/jianantian/orchest/compare/v0.3.0-rc.2...v0.3.0-rc.3
[0.3.0-rc.2]: https://github.com/jianantian/orchest/compare/v0.3.0-rc.1...v0.3.0-rc.2
[0.3.0-rc.1]: https://github.com/jianantian/orchest/compare/v0.2.0...v0.3.0-rc.1
[0.2.0]: https://github.com/jianantian/orchest/releases/tag/v0.2.0
[2.0.0]: https://github.com/jianantian/orchest/compare/v1.2.0...v2.0.0
[1.2.0]: https://github.com/jianantian/orchest/compare/v1.1.0...v1.2.0
[1.1.0]: https://github.com/jianantian/orchest/compare/v1.0.0...v1.1.0
[1.0.0]: https://github.com/jianantian/orchest/releases/tag/v1.0.0
[1.0.0-rc.1]: https://github.com/jianantian/orchest/releases/tag/v1.0.0-rc.1
