/**
 * Hand-written public types for `orchest-sdk`.
 *
 * Layout: `index.js` is the runtime and — through the JSDoc annotations on its
 * functions and classes — the source of the declarations in the generated
 * `index.d.ts`. Data shapes that have no runtime counterpart live here;
 * `native.d.ts` declares the napi addon surface in terms of them, and
 * `public.d.ts` re-exports all three as the package's `types` entry.
 */

export interface AgentOptions {
  /** Human-readable identity used by run and handoff logs. */
  name: string;
  model: string;
  systemPrompt: string;
  skillsDir?: string;
  /** Exact manifest names. An empty list permits no skills. */
  allowedSkills?: string[];
  /** Require a complete JSON object validated locally before run_completed. */
  resultSchema?: Record<string, unknown>;
  /** load_only adds no general file reader or bundled executables. */
  skillToolPolicy?: "full" | "load_only";
  /** Progressive skill disclosure; pass `false` to disable prompt injection and the load_skill tool. */
  skillDisclosure?: boolean;
  apiKey?: string;
  apiKeyEnv?: string;
  apiUrl?: string;
  maxTokens?: number;
  requestOptions?: RequestOptions;
  budget?: BudgetOptions;
  /** Run-level approval policy: "perTool" | "none" | "all". */
  approvalMode?: string;
  /**
   * Set to `true` to enable the recommended model retry policy
   * (429 / 5xx / timeout / stream-interrupt, 3 retries, exponential
   * backoff 1s→30s with jitter). Default: no retries.
   */
  retry?: boolean;
}

export interface CompletionOptions {
  model: string;
  user: string;
  system?: string;
  apiKey?: string;
  apiKeyEnv?: string;
  apiUrl?: string;
  jsonMode?: boolean;
  retry?: boolean;
  requestOptions?: RequestOptions;
}

export type DecisionDescription = string | unknown[] | Record<string, unknown>;
export type DecisionQuestion =
  | { type: "boolean"; instructions: DecisionDescription; criteria?: { true: DecisionDescription; false: DecisionDescription } }
  | { type: "choice"; instructions: DecisionDescription; criteria: Record<string, DecisionDescription | null> }
  | { type: "score"; instructions: DecisionDescription; criteria: DecisionDescription[] };
export type DecisionAnswer =
  | { type: "boolean"; probability: number }
  | { type: "choice"; choice: string; probabilities?: Record<string, number>; confidence?: number }
  | { type: "score"; score: number; legend?: Record<string, unknown>; probabilities?: Record<string, number>; confidence?: number };
export interface GenerationOptions {
  provider: string;
  model: string;
  output: "image" | "video" | "music";
  prompt: string;
  service?: string;
  apiKey?: string;
  apiKeyEnv?: string;
  apiUrl?: string;
  /** Total wait across submission, polling and fetch. Defaults to 300000 ms. */
  timeoutMs?: number;
  params?: Record<string, unknown>;
  music?: Record<string, unknown>;
  /** Stops local waiting. The provider may still finish the job. */
  signal?: AbortSignal;
}

export type GenerationAsset = {
  role: "primary" | "preview" | "cover";
} & (
  | { kind: "url"; url: string; media_type: string | null }
  | { kind: "bytes"; data: number[]; media_type: string }
);

export interface GenerationResult {
  assets: GenerationAsset[];
  diagnostic_metadata?: Record<string, unknown>;
  duration_secs?: number;
  timed_text?: { segments: { text: string; start: number; end?: number }[] };
  track_meta?: Pick<GenerationResult, "duration_secs" | "timed_text">[];
}

export interface DecisionOptions {
  model: string;
  state: unknown;
  questions: Record<string, DecisionQuestion>;
  apiKey?: string;
  apiKeyEnv?: string;
  apiUrl?: string;
  timeoutMs?: number;
}
export interface DecisionResponse {
  model: string;
  answers: Record<string, DecisionAnswer>;
  usage?: { input_tokens: number; output_tokens: number; cost_usd?: number };
  id?: string;
  provider?: string;
}

export interface TranscribeOptions {
  format: "m4a" | "aac" | "wav" | "mp3" | "pcm";
  language?: string;
  /** Provider name such as `"deepgram"`; `provider/model` is rejected. */
  provider?: string;
  /** Model id of `provider`; requires `provider`. */
  model?: string;
  apiKey?: string;
  apiKeyEnv?: string;
  apiUrl?: string;
  options?: Record<string, unknown>;
}

export interface ProviderErrorDetails {
  message: string;
  code?: string;
  provider?: string;
  model?: string;
  status?: number;
  retryAfterSecs?: number;
  upstream?: unknown;
  diagnosticMetadata?: unknown;
}

export interface AsrContextMessage {
  role: "user" | "assistant";
  text: string;
}

/** Streaming accepts Ogg in addition to the shared transcription formats. */
export type AsrStreamInput = Omit<AsrStreamOptions, "format"> & {
  format: AsrStreamOptions["format"] | "ogg";
};

export interface AsrStreamOptions extends TranscribeOptions {
  /** Only the orchest_stream object is reserved here. Other keys remain provider options. */
  options?: Record<string, unknown> & {
    orchest_stream?: {
      startup_timeout_ms?: number;
      finish_timeout_ms?: number;
      /** Emit a content-free session summary via extras. */
      diagnostics?: boolean;
      /** Request audio offsets for segment snapshots where available. */
      timing?: boolean;
      [key: string]: unknown;
    };
  };
  sampleRate: number;
  context?: AsrContextMessage[];
}

/** Provisional text; the next draft of the same segment replaces it. */
export interface AsrDraftEvent {
  kind: "draft";
  text: string;
  segment_id: string | null;
}
/** Confirmed text; `update` says whether it appends to or replaces the segment. */
export interface AsrStableEvent {
  kind: "stable";
  text: string;
  segment_id: string | null;
  update: "append" | "snapshot";
}
/** One round of speech ended; `segment_id` names the stable it ends. */
export interface AsrTurnEvent {
  kind: "turn";
  segment_id: string | null;
}
export interface AsrSessionStartedEvent {
  kind: "session_started";
  session_id: string | null;
}
export interface AsrRouteSelectedEvent {
  kind: "route_selected";
  provider: string;
  model: string;
}
export interface AsrSessionClosedEvent {
  kind: "session_closed";
}
/**
 * A provider error; fatal errors also end the stream and reject `wait()`.
 * `operation` is `"finalize"` when the error answers a `finalize()` call; such
 * an error is never fatal, though an upstream failure or the session closing
 * still ends the stream right after it.
 */
export interface AsrErrorEvent {
  kind: "error";
  code: string | null;
  message: string;
  fatal: boolean;
  operation: string | null;
  /** The upstream's own error detail (`code`, `message`, …), when it sent one. */
  upstream: { code: string | null; message: string | null; body: unknown } | null;
}
/** Provider-specific detail outside the draft / stable / turn model. */
export interface AsrExtrasEvent {
  kind: "extras";
  data: unknown;
}
export type AsrStreamEvent =
  | AsrDraftEvent
  | AsrStableEvent
  | AsrTurnEvent
  | AsrSessionStartedEvent
  | AsrRouteSelectedEvent
  | AsrSessionClosedEvent
  | AsrErrorEvent
  | AsrExtrasEvent;

export interface RequestOptions {
  thinking?: "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max";
  thinkingBudgetTokens?: number;
  includeThinking?: boolean;
  compatibilityPolicy?: "coerce" | "strict";
  maxTokens?: number;
  temperature?: number;
  topP?: number;
  cachePolicy?: "none" | "auto" | "long";
}

export interface BudgetOptions {
  maxTokens?: number;
  maxToolCalls?: number;
  maxDurationSecs?: number;
  maxCostUsd?: number;
}

export interface ToolRegistration {
  name: string;
  description: string;
  inputSchema: Record<string, unknown>;
  sideEffect?: boolean;
  /** "never" | "whenRisky" | "always". */
  approval?: string;
}

export interface ToolWithHandler {
  name: string;
  description: string;
  inputSchema: Record<string, unknown>;
  handler(input: Record<string, unknown>): unknown;
  sideEffect?: boolean;
  approval?: string;
}

/** Why a run was cancelled. */
export type CancelReason = "user" | "timeout" | "upstream" | "host_disconnected" | "watcher";

export type ToolEffect =
  | "read"
  | "write_workspace"
  | "write_outside"
  | "network"
  | "credential"
  | "destructive"
  | "process";

export interface ToolMetadata {
  /** Declared effects; `null` when unknown (treated as having side effects). */
  effects: ToolEffect[] | null;
  approval: string;
  cost_hint: unknown;
  timeout: unknown;
  max_output_tokens: number | null;
  source: unknown;
}

export interface ToolExecutionError {
  message: string;
  kind: string;
  retry: string;
  code: string | null;
  next_step: string | null;
}

export interface TokenUsage {
  input_tokens: number;
  output_tokens: number;
  reasoning_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  details: Record<string, number>;
}

export interface OptionAdjustment {
  option: string;
  requested: unknown;
  applied: unknown;
  reason: string;
}

export type StreamEvent =
  | { Text: { delta: string } }
  | "ThinkingStart"
  | { Thinking: { delta: string } }
  | { ThinkingEnd: { signature?: string | null; provider_details?: unknown } }
  | { ToolUseStart: { id: string; name: string } }
  | { ToolUseArgsChunk: { id: string; delta: string } }
  | { ToolUseEnd: { id: string } }
  | { Done: { usage: TokenUsage } }
  | unknown;

/**
 * Model stop reason for the completing turn, in the core serde JSON shape.
 * "EndTurn" means the output is complete; "MaxTokens" means it is truncated —
 * continue generation, retry with a larger token budget, or fail; do not
 * persist truncated output as-is.
 */
export type StopReason =
  | "EndTurn"
  | "ToolUse"
  | "MaxTokens"
  | "StopSequence"
  | "ContentFilter"
  | "Refusal"
  | "ContextWindowExceeded"
  | "Pause"
  | "Interrupted"
  | { Other: string };

/**
 * Structured run-failure classification, in the core serde JSON shape.
 * "BudgetExceeded" — the run's budget guard fired; "MaxStepsReached" — the
 * run hit its step ceiling; "ContextWindowExceeded" — request too large; "Other" — any other failure, including events
 * emitted before this field existed. Dispatch on this, not on `error` text.
 */
export type RunFailureKind = "BudgetExceeded" | "MaxStepsReached" | "ContextWindowExceeded" | "Other";

/** The host's answer to a blocking request. */
export interface RequestResponse {
  /** A bare "approve" / "deny", or the tagged form (`answer` carries a payload). */
  decision:
    | "approve"
    | "deny"
    | { type: "approve" }
    | { type: "deny"; reason?: string | null }
    | { type: "answer"; payload: unknown };
  /** "session" remembers an approval for the rest of the session. Default "once". */
  scope?: "once" | "session";
  session_rules?: unknown;
}

/** What a run supports. */
export interface Capabilities {
  session_inspection: boolean;
  conditional_resume: boolean;
  durable_approval: boolean;
  reliable_input: boolean;
  resume: boolean;
  preemptive_cancel: boolean;
  approval_scopes: Array<"once" | "session">;
  builtin_request_kinds: string[];
  host_request_kinds: boolean;
  parallel_tools: boolean;
  delegation: boolean;
  effects: ToolEffect[];
  enforcement: {
    backend: string | null;
    isolation: "none" | "soft" | "hard";
    permission_gate: "none" | "soft" | "hard";
    code_execution: "none" | "soft" | "hard" | null;
    read_only: "none" | "soft" | "hard";
  };
  lossless_events: boolean;
}

/** One incremental piece of an assistant message (`message_updated`). */
export type MessageDelta =
  | { type: "text"; text: string }
  | { type: "thinking"; text: string }
  | { type: "tool_use_args"; tool_use_id: string; delta: string };

/** A blocking request waiting for the host (`request_opened`). */
export interface PendingRequest {
  id: string;
  /** The run that raised it (a child run for delegated work). */
  run_id: string;
  /** "tool_approval", "durable_tool_approval", "retry_approval", or a host-defined kind. */
  kind: string;
  payload: unknown;
  target: unknown;
}

/** A root terminal event or the durable approval pause returned by Run.wait(). */
export type RunResult =
  | Extract<RuntimeEvent, { type: "run_completed" | "run_failed" | "run_aborted" }>
  | (Extract<RuntimeEvent, { type: "request_opened" }> & {
      request: { kind: "durable_tool_approval" };
    });

export interface ModelFailureDiagnostic {
  source: "model";
  stage: "transport" | "timeout" | "http" | "stream";
  status: number | null;
  category: string | null;
  parameter: string | null;
  retry_after_secs: number | null;
}

export interface ToolBatchDiagnostic {
  source: "tool_batch";
  category: "stop_reason_mismatch" | "tool_choice_mismatch" | "parallel_not_allowed"
    | "missing_id" | "duplicate_id" | "missing_name" | "invalid_arguments"
    | "invalid_schema" | "unavailable_tool";
  tool: string | null;
  call_index: number | null;
  schema_path: string | null;
  executed: false;
}

/**
 * Events on the run stream, in the binding wire shape: serde's externally
 * tagged form plus `type` (snake_case discriminant) and an injected
 * `run_depth` / `child_run_id` pair. One variant per core `RuntimeEvent`
 * variant; `scripts/check-ts-event-variants.sh` fails when the two drift.
 */
export type RuntimeEvent =
  | { type: "run_started"; run_id: string; run_depth: number; child_run_id: string | null }
  | { type: "model_call_started"; step: number; run_depth: number; child_run_id: string | null }
  | { type: "model_stream_chunk"; delta: StreamEvent; run_depth: number; child_run_id: string | null }
  | { type: "message_started"; message_id: string; step: number; run_depth: number; child_run_id: string | null }
  | { type: "message_updated"; message_id: string; delta: MessageDelta; run_depth: number; child_run_id: string | null }
  | { type: "message_ended"; message_id: string; content: unknown[]; stop_reason: string | null; run_depth: number; child_run_id: string | null }
  | { type: "model_call_completed"; tokens: TokenUsage; option_adjustments?: OptionAdjustment[]; run_depth: number; child_run_id: string | null }
  | { type: "model_retry"; diagnostic?: ModelFailureDiagnostic; attempt: number; error: string; next_delay: unknown; run_depth: number; child_run_id: string | null }
  | { type: "tool_call_started"; tool: string; metadata: ToolMetadata; input: unknown; run_depth: number; child_run_id: string | null }
  | { type: "tool_call_update"; tool: string; tool_call_id: string; partial: unknown; run_depth: number; child_run_id: string | null }
  | { type: "tool_call_completed"; tool: string; output: unknown; duration: unknown; run_depth: number; child_run_id: string | null }
  | { type: "tool_call_failed"; tool: string; error: ToolExecutionError; run_depth: number; child_run_id: string | null }
  | { type: "tool_call_retry"; tool: string; attempt: number; previous_error: ToolExecutionError; next_delay: unknown; run_depth: number; child_run_id: string | null }
  | { type: "tool_call_batch_started"; batch_id: string; tool_count: number; run_depth: number; child_run_id: string | null }
  | { type: "tool_call_batch_item_started"; batch_id: string; tool: string; requested_order: number; run_depth: number; child_run_id: string | null }
  | { type: "tool_call_batch_item_completed"; batch_id: string; tool: string; requested_order: number; completion_order: number; run_depth: number; child_run_id: string | null }
  | { type: "async_tool_started"; tool: string; job_id: string; run_depth: number; child_run_id: string | null }
  | { type: "async_tool_progress"; tool: string; job_id: string; status: unknown; run_depth: number; child_run_id: string | null }
  | { type: "async_tool_completed"; tool: string; job_id: string; output: unknown; elapsed: unknown; run_depth: number; child_run_id: string | null }
  | { type: "skill_content_read"; skill_name: string; file: string; tokens: number; run_depth: number; child_run_id: string | null }
  | { type: "tool_dispatched"; tool_use_id: string; tool_name: string; run_depth: number; child_run_id: string | null }
  | { type: "tool_settled"; tool_use_id: string; is_error: boolean; error_code: string | null; run_depth: number; child_run_id: string | null }
  | { type: "permission_decided"; tool_call_id: string; tool: string; decision: unknown; run_depth: number; child_run_id: string | null }
  | { type: "approval_requested"; request_id: string; kind: string; payload: unknown; tool_call: unknown; context?: unknown; run_depth: number; child_run_id: string | null }
  | { type: "approval_granted"; request_id: string; tool_call: unknown; context?: unknown; run_depth: number; child_run_id: string | null }
  | { type: "approval_denied"; request_id: string; tool_call: unknown; context?: unknown; run_depth: number; child_run_id: string | null }
  | { type: "request_opened"; request: PendingRequest; run_depth: number; child_run_id: string | null }
  | { type: "request_resolved"; request_id: string; kind: string; resolution: unknown; run_depth: number; child_run_id: string | null }
  | { type: "budget_warning"; used: unknown; limit: unknown; run_depth: number; child_run_id: string | null }
  | { type: "runtime_warning"; message: string; run_depth: number; child_run_id: string | null }
  | { type: "skill_missing_capabilities"; skill_name: string; run_depth: number; child_run_id: string | null }
  | { type: "skill_load_warning"; path: string; reason: string; run_depth: number; child_run_id: string | null }
  | { type: "context_compacted"; removed_messages: number; summary_tokens: number; run_depth: number; child_run_id: string | null }
  | { type: "sub_agent_started"; parent_run_id: string; child_run_id: string; config_summary: unknown; run_depth: number }
  | { type: "sub_agent_completed"; child_run_id: string; output: unknown; budget_used: unknown; run_depth: number }
  | { type: "sub_agent_failed"; child_run_id: string; error: string; run_depth: number }
  | { type: "child_run_event"; child_run_id: string; run_depth: number; event: RuntimeEvent }
  | { type: "sub_agent_event"; parent_run_id: string; child_run_id: string; run_depth: number; event: RuntimeEvent }
  | { type: "hook_panicked"; hook_name: string; message: string; run_depth: number; child_run_id: string | null }
  | { type: "agent_updated"; previous_agent: string; new_agent: string; run_depth: number; child_run_id: string | null }
  | { type: "events_dropped"; subscriber_id: number; count: number; from_seq: number; to_seq: number; run_depth: number; child_run_id: string | null }
  | { type: "run_restarted"; attempt: number; run_depth: number; child_run_id: string | null }
  | { type: "run_completed"; output: unknown; stop_reason: StopReason; run_depth: number; child_run_id: string | null }
  | { type: "run_failed"; diagnostic?: ModelFailureDiagnostic | ToolBatchDiagnostic; error: string; kind: RunFailureKind; run_depth: number; child_run_id: string | null }
  | { type: "run_aborted"; reason: string | null; cancel_reason: CancelReason | null; run_depth: number; child_run_id: string | null }
  | { type: "processes_terminated"; terminated: number | null; error: string | null; run_depth: number; child_run_id: string | null };

/** One recorded boundary of a model attempt. */
export type AttemptMetadata = {
  kind: "attempt_started";
  attempt_id: string;
  run_id: string;
  step: number;
  ordinal: number;
  purpose: "agent_step" | "compaction_summary";
  provider: string | null;
  model: string | null;
} | {
  kind: "attempt_finished";
  attempt_id: string;
  run_id: string;
  step: number;
  outcome: "returned" | "adapter_error" | "cancelled";
};

export interface AttemptPage {
  records: AttemptMetadata[];
  next_cursor: string | null;
  invalid_records: number;
  expired_records: number;
  observed_drops: number;
}

/** File-backed Session v2 storage selected by the host. */
/** Integers above Number.MAX_SAFE_INTEGER are returned as decimal strings. */
export type SessionInteger = number | string;
export interface ExecutionDescription {
  model?: string;
  window?: number;
  tools?: Record<string, string | null>;
  authorization_domain?: string;
  policy_revision?: string;
}
export interface Observation {
  scope: string;
  session_id: string;
  instance: string;
  seq: SessionInteger;
}
export type Comparison = "not_compared" | "unknown" | "same" | "changed";
export interface SessionUsage {
  tokens_used: SessionInteger;
  cost_usd: number;
  tool_calls_used: number;
}
export interface SessionInspection {
  approvals?: ApprovalView[];
  schema: string;
  session_id: string;
  observation: Observation | null;
  observed_seq: SessionInteger;
  durable_seq: SessionInteger | null;
  start_seq: SessionInteger;
  run_id: string;
  agent: string;
  terminal: { seq: SessionInteger; kind: "completed" | "failed" | "aborted" } | null;
  last_completed_step: number | null;
  open_step: number | null;
  open_step_seq: SessionInteger | null;
  calls: Array<{ id: string; start_seq: SessionInteger; step_seq: SessionInteger;
    state: "recorded" | "dispatched" | "settled"; dispatch_seq: SessionInteger | null; result_seq: SessionInteger | null }>;
  requests: Array<{ id: string; start_seq: SessionInteger; opened_seq: SessionInteger; resolved_seq: SessionInteger | null }>;
  usage: {
    settled: SessionUsage | null;
    settled_seq: SessionInteger | null;
    unconfirmed_steps: SessionInteger[];
    needs_reconciliation: boolean;
    attempts: Array<{ instance: string; start_seq: SessionInteger; step_seq: SessionInteger;
      attempt_id: string; summary: boolean; usage: SessionUsage }>;
  };
  configuration: {
    source_seq: SessionInteger | null;
    model: Comparison;
    window: Comparison;
    authorization_domain: Comparison;
    policy_revision: Comparison;
    tools: Comparison;
    tool_versions: Record<string, Comparison>;
  };
}
export interface ApprovalKey { address: InputAddress; request: string; revision: SessionInteger }
export type ApprovalAction = "approve" | "deny" | "cancel";
export interface ApprovalReply { key: ApprovalKey; action: ApprovalAction; audit: string }
export interface ApprovalView {
  key: ApprovalKey;
  work: SessionInteger;
  launch: SessionInteger;
  step: number;
  call: string;
  expires_ms: SessionInteger;
  decision: ApprovalAction | null;
  decided_ms: SessionInteger | null;
  cancelled_ms: SessionInteger | null;
  dispatch: SessionInteger | null;
  result: SessionInteger | null;
  stage: "unconfirmed" | "waiting" | "revalidate" | "denied" | "expired" | "cancelled" | "unknown" | "settled";
}
export type ApprovalResult =
  | { report: { observation: Observation; durable_seq: SessionInteger | null; approvals: ApprovalView[] } }
  | { decision: ApprovalView }
  | { error: "unsupported" | "busy" | "stale" | "conflict" | "expired" | "closed" | "pending" | "invalid" | "storage" | "arguments" };
export interface ContextResource {
  scope: string;
  object: string;
  generation: string;
  revision: string;
  range: string;
}
export interface ContextOptions {
  allow_history: boolean;
  allow_summary?: boolean;
  allow_fork?: boolean;
  required?: ContextResource[];
  require_current?: ContextResource[];
  facts?: {
    reads?: {tool: string; input: unknown; resource: ContextResource; text_sha256: string}[];
    values?: {resource: ContextResource; text: string}[];
    current?: ContextResource[];
    replacements?: {previous: ContextResource; current: ContextResource}[];
    invalid_ranges?: [ContextResource, string[]][];
    evidence?: {result_seq: number; depends_on: ContextResource[]; valid_until_ms: number}[];
  };
}
export interface LocalSession {
  context?: ContextOptions;
  durableApproval?: { directory: string; ttl_ms: number; key?: ApprovalKey };
  description?: ExecutionDescription;
  observation?: Observation;
  sqlitePath: string;
  sessionId: string;
}

export interface HistoryMessage {
  /** "system" | "user" | "assistant" | "tool" (plus provider-specific roles). */
  role: string;
  /**
   * Content blocks in the core serde JSON shape, e.g. `{ Text: "..." }`,
   * `{ ToolUse: { id, name, input } }`, or `{ ToolResult: { tool_use_id, content } }`.
   * ToolUse blocks belong in assistant messages, each matching ToolResult in
   * the immediately following user message.
   */
  content: Array<Record<string, unknown>>;
}

export type TtsAudioFormat =
  | "pcm" | "pcm16_le" | "wav" | "wav_pcm16_le" | "opus" | "ogg_opus"
  | "mp3" | "m4a" | "aac" | "ogg" | "flac";

export interface TtsOptions {
  provider: string;
  voice: string;
  format: TtsAudioFormat;
  model?: string;
  apiKey?: string;
  apiKeyEnv?: string;
  apiUrl?: string;
  providerOptions?: Record<string, unknown>;
  options?: Record<string, unknown>;
}

export interface VoiceQuantity {
  value: number;
  source: "provider_reported" | "provider_billed" | "input_estimate";
}

export interface VoiceRate {
  currency: string;
  unit: "audio_second" | "billed_character";
  price_per_unit: number;
  scope: string;
  source_url: string;
}

export interface VoiceCostEstimate {
  amount: number;
  rate: VoiceRate;
}

export interface VoiceUsage {
  provider: string;
  model: string;
  outcome: "completed" | "cancelled" | "failed";
  audio_duration_ms: VoiceQuantity | null;
  input_characters: number | null;
  billed_characters: number | null;
  cost_estimate: VoiceCostEstimate | null;
}

export interface TtsResult {
  audio: Uint8Array;
  format: TtsAudioFormat;
  usage: VoiceUsage | null;
}

export interface TtsWord {
  text: string;
  start_ms: number;
  end_ms: number;
}

export interface TtsWordsEvent {
  kind: "words";
  context_id: number;
  flush_id: number | null;
  audio_start_sequence: number;
  words: TtsWord[];
}

/** An explicitly capability-aware duplex stream may include native word timing. */
export type TtsDuplexEvent = TtsStreamEvent | TtsWordsEvent;

export type TtsStreamEvent =
  | { kind: "audio"; audio: Uint8Array; format: TtsAudioFormat; sequence: number; context_id: number | null; flush_id: number | null }
  | { kind: "flush_accepted" | "flushed"; context_id: number; flush_id: number }
  | { kind: "cancelled" | "context_ended"; context_id: number }
  | { kind: "done" | "session_closed" }
  | { kind: "error"; code: string; message: string; status: number | null; fatal: false };

export interface InputAddress { scope: string; instance: string; session_id: string }
export interface InputMedia { source: { type: "base64"; media_type: string; data: string } }
export interface InputRequest {
  address?: InputAddress;
  command: "inspect" | { query: string } | { withdraw: string } | { submit: {
    id: string; role: "user"; mode: "follow_up" | { correction: { work: SessionInteger } };
    content: Array<{ Text: string } | { Image: InputMedia & {detail?: string} } |
      { Audio: InputMedia } | { Video: InputMedia & {detail?: string; fps?: number; max_long_side_pixel?: number} }>;
  } };
}
export interface InputReceipt {
  address: InputAddress;
  observed: SessionInteger;
  durable: SessionInteger | null;
  pending: boolean;
  active: SessionInteger | null;
  status: null | {
    state: "accepted" | "included" | "withdrawn" | "completed" | "failed" | "cancelled";
    accepted: SessionInteger;
    work: SessionInteger | null;
    launch: SessionInteger | null;
    step: number | null;
    included: SessionInteger | null;
    terminal: SessionInteger | null;
  };
}
export type InputResult = { receipt: InputReceipt } | {
  error: "unsupported" | "busy" | "stale" | "conflict" | "missing" | "invalid" |
    "closed" | "included" | "corrupt" | "storage" | "pending";
};

/** Authorized Session instance and event range (after, through]. Defaults to the full confirmed prefix. */
export interface ResultQuery {
  address: InputAddress;
  after?: SessionInteger;
  through?: SessionInteger | null;
}
export interface CommittedResult {
  seq: SessionInteger;
  start_seq: SessionInteger;
  work_seq: SessionInteger | null;
  outcome:
    | { kind: "completed"; output: unknown; stop_reason: StopReason }
    | { kind: "failed"; failure_kind: RunFailureKind }
    | { kind: "aborted"; cancel_reason: CancelReason | null };
}
export type CommittedResults =
  | { kind: "page"; address: InputAddress; through: SessionInteger; results: CommittedResult[] }
  | { kind: "error"; error: "invalid" | "stale" | "unsupported" | "unconfirmed" |
      "storage_missing" | "session_missing" | "empty_log" | "corrupt_log" |
      "unsupported_schema" | "permission_denied" | "read_conflict" | "storage_error" };
