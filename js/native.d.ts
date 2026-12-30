/**
 * Native addon surface (`orchest_node.<platform>.node`) plus the wire types it returns.
 *
 * Shared option and wire types live in `index.d.ts`; this file declares only
 * the napi classes and functions, typed in terms of them.
 */

import type {
  AgentOptions,
  AttemptPage,
  AsrStreamEvent,
  AsrStreamInput,
  CancelReason,
  Capabilities,
  CompletionOptions,
  DecisionOptions,
  DecisionResponse,
  HistoryMessage,
  RequestResponse,
  RunResult,
  RuntimeEvent,
  LocalSession,
  ToolEffect,
  TranscribeOptions,
} from "./types";

export function approvalSession(session: LocalSession, reply?: import("./types").ApprovalReply): Promise<import("./types").ApprovalResult>;
export function inspectSession(session: LocalSession): Promise<import("./types").SessionInspection>;

export class NativeGeneration {
  generate(input: string): Promise<import("./types").GenerationResult>;
  stopWaiting(): void;
}

export class NativeAsrStream {
  sendAudio(audio: Uint8Array): Promise<void>;
  finalize(): Promise<void>;
  cancel(): void;
  finish(): void;
  wait(): Promise<void>;
}

export function _startAsrStream(
  options: AsrStreamInput,
  onEvent: (event: AsrStreamEvent) => void,
): Promise<NativeAsrStream>;

export function _complete(options: CompletionOptions): Promise<string>;
export function _decide(options: DecisionOptions): Promise<DecisionResponse>;
export function _transcribe(audio: Uint8Array, options: TranscribeOptions): Promise<string>;

export class NativeEvidenceStore {
  authorize(sqlitePath: string, sessionId: string): Promise<NativeAttemptReader>;
}

export class NativeAttemptReader {
  read(cursor: string | undefined, limit: number): Promise<AttemptPage>;
  revoke(): Promise<void>;
}

export function _openEvidenceStore(path: string): Promise<NativeEvidenceStore>;

export function reliableInput(session: LocalSession, request: import("./types").InputRequest): Promise<import("./types").InputResult>;

export class NativeRun {
  reliableInput(request: import("./types").InputRequest): Promise<import("./types").InputResult>;
  nextEvent(): Promise<RuntimeEvent | null | undefined>;
  wait(): Promise<RunResult>;
  close(): Promise<void>;
  cancel(reason?: CancelReason, message?: string): boolean;
  respond(requestId: string, payload: RequestResponse): Promise<void>;
  capabilities(): Capabilities;
}

export class Agent {
  constructor(options: AgentOptions);
  /** @internal */
  _startRun(input: string, messages?: HistoryMessage[], session?: LocalSession, evidence?: NativeEvidenceStore): Promise<NativeRun>;
  /** @internal */
  _resumeSession(session?: LocalSession, input?: string, evidence?: NativeEvidenceStore): Promise<NativeRun>;

  /** Delegate a string input to a configured Agent. The default key is question. */
  registerAgentTool(name: string, description: string, agent: Agent, inputKey?: string): void;

  /** Register the native write_file tool. Approval defaults to always. */
  registerWriteFileTool(approval?: "never" | "whenRisky" | "always"): void;

  /** Register a tool with schema only (no handler — tool calls will error). */
  registerTool(options: {
    name: string;
    description: string;
    inputSchema: Record<string, unknown>;
    sideEffect?: boolean;
    /** Declared effects; overrides `sideEffect` when given. */
    effects?: ToolEffect[];
    /** "never" | "whenRisky" | "always". */
    approval?: string;
  }): void;

  /** Register a tool with an executable handler function. */
  registerToolWithHandler<TInput = Record<string, unknown>, TOutput = unknown>(
    name: string,
    description: string,
    inputSchema: Record<string, unknown>,
    handler: (input: TInput) => TOutput,
    options?: { sideEffect?: boolean; effects?: ToolEffect[]; approval?: string },
  ): void;

  /**
   * Register an async tool with a separate poll handler.
   * `handler(input)` returns `{ job_id, poll_interval_ms? }`.
   * `pollHandler(jobId)` returns `{ status, progress?, message?, result?, error? }`.
   */
  registerAsyncToolWithHandler<
    TInput = Record<string, unknown>,
    TJob extends { job_id: string; poll_interval_ms?: number } = { job_id: string; poll_interval_ms?: number },
    TPoll = unknown,
  >(
    name: string,
    description: string,
    inputSchema: Record<string, unknown>,
    handler: (input: TInput) => TJob,
    pollHandler: (jobId: string) => TPoll,
    options?: { sideEffect?: boolean; effects?: ToolEffect[]; approval?: string },
  ): void;

  /**
   * Run the agent and return all events as an array. The underlying napi
   * method is async, so the promise always resolves with the events.
   * `messages` (optional) is the prior conversation for a multi-turn start;
   * `input` is the new user turn.
   */
  runSync(input: string, messages?: HistoryMessage[]): Promise<RuntimeEvent[]>;

  /**
   * Stream events as they arrive; calls `onEvent` for each one. Synchronous:
   * the callback drives delivery and the call returns once streaming starts.
   * `messages` (optional) is the prior conversation for a multi-turn start.
   */
  runStream(
    input: string,
    onEvent: (event: RuntimeEvent) => void,
    messages?: HistoryMessage[],
  ): void;

  /**
   * Answer request `requestId` of the active run (the `request_id` of an
   * `approval_requested` event, or `request.id` of a `request_opened` one).
   */
  respond(requestId: string, payload: RequestResponse): void;

  /**
   * Cancel the active run. Returns `true` when this call cancelled it,
   * `false` when it was already cancelled or no run is active.
   */
  abort(reason?: CancelReason, message?: string): boolean;

  /** What a run of this agent supports. */
  capabilities(): Capabilities;
}

export class NativeTtsStream {
  nextEvent(): Promise<import("./types").TtsDuplexEvent | null>;
  command(action: string, text?: string): Promise<void>;
  usage(): Promise<import("./types").VoiceUsage | null>;
  abort(): Promise<void>;
}

export function _synthesize(
  text: string,
  options: import("./types").TtsOptions,
): Promise<import("./types").TtsResult>;

export function _openTtsStream(
  options: import("./types").TtsOptions,
  text?: string,
): Promise<NativeTtsStream>;
export function readResults(session: LocalSession, query: import("./types").ResultQuery): Promise<string>;
