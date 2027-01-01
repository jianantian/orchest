"use strict";

// The addon comes from the platform package or a local `npm run build:native`;
// js/native.d.ts declares its surface.
const native = /** @type {typeof import("./native")} */ (require("./load-native.js").loadNative());
const PROVIDER_ERROR_PREFIX = "__ORCHEST_PROVIDER_ERROR__:";

/**
 * Structured provider failure, normalized across the atomic APIs.
 */
class ProviderError extends Error {
  /** @type {string | undefined} */ code;
  /** @type {string | undefined} */ provider;
  /** @type {string | undefined} */ model;
  /** @type {number | undefined} */ status;
  /** @type {number | undefined} */ retryAfterSecs;
  /** @type {unknown} */ upstream;
  /** @type {unknown} */ diagnosticMetadata;

  /** @param {import("./types").ProviderErrorDetails} details */
  constructor(details) {
    super(details.message);
    this.name = "ProviderError";
    Object.assign(this, details);
  }
}

/**
 * @param {unknown} value
 * @returns {value is PromiseLike<unknown>}
 */
function isThenable(value) {
  return (
    ((typeof value === "object" && value !== null) || typeof value === "function") &&
    "then" in value &&
    typeof value.then === "function"
  );
}

/**
 * Rebuild a `ProviderError` from the prefixed message the native layer throws;
 * pass anything else through untouched.
 *
 * @param {unknown} error
 * @returns {unknown}
 */
function normalizeProviderError(error) {
  const message = error instanceof Error ? error.message : String(error);
  if (!message.startsWith(PROVIDER_ERROR_PREFIX)) {
    return error;
  }
  try {
    return new ProviderError(JSON.parse(message.slice(PROVIDER_ERROR_PREFIX.length)));
  } catch {
    return error;
  }
}

/**
 * One provider-neutral chat completion, without an agent run.
 *
 * @param {import("./types").CompletionOptions} options
 * @returns {Promise<string>}
 */
async function complete(options) {
  try {
    return await native._complete(options);
  } catch (error) {
    throw normalizeProviderError(error);
  }
}

/**
 * Typed boolean/choice/score judgments over one shared state, without an agent
 * run.
 *
 * @param {import("./types").DecisionOptions} options
 * @returns {Promise<import("./types").DecisionResponse>}
 */
async function decide(options) {
  try {
    return await native._decide(options);
  } catch (error) {
    throw normalizeProviderError(error);
  }
}

/**
 * Submit once and wait for generated assets. Aborting stops local waiting.
 * This call cannot resume an unfetched job.
 * @param {import("./types").GenerationOptions} options
 * @returns {Promise<import("./types").GenerationResult>}
 */
async function generate({ signal, ...options }) {
  const task = new native.NativeGeneration();
  const stop = () => task.stopWaiting();
  if (signal?.aborted) stop();
  else signal?.addEventListener("abort", stop, { once: true });
  try {
    return await task.generate(JSON.stringify(options));
  } catch (error) {
    throw normalizeProviderError(error);
  } finally {
    signal?.removeEventListener("abort", stop);
  }
}

/**
 * One-shot speech recognition over finished audio bytes.
 *
 * @param {Uint8Array} audio
 * @param {import("./types").TranscribeOptions} options
 * @returns {Promise<string>}
 */
async function transcribe(audio, options) {
  try {
    return await native._transcribe(audio, options);
  } catch (error) {
    throw normalizeProviderError(error);
  }
}

/**
 * Synthesize one complete text into audio bytes and usage metadata.
 * @param {string} text
 * @param {import("./types").TtsOptions} options
 * @returns {Promise<import("./types").TtsResult>}
 */
async function synthesize(text, options) {
  try {
    return await native._synthesize(text, options);
  } catch (error) {
    throw normalizeProviderError(error);
  }
}

/** @template {import("./types").TtsDuplexEvent} [E=import("./types").TtsStreamEvent] */
class TtsStream {
  /** @type {import("./native").NativeTtsStream} */ #stream;

  /** @param {import("./native").NativeTtsStream} stream */
  constructor(stream) {
    this.#stream = stream;
  }

  /** @returns {AsyncGenerator<E, void, unknown>} */
  async *[Symbol.asyncIterator]() {
    try {
      for (;;) {
        const event = await this.#stream.nextEvent();
        if (event === null) return;
        // The native driver emits words only for an explicit duplex request.
        yield /** @type {E} */ (event);
      }
    } catch (error) {
      throw normalizeProviderError(error);
    } finally {
      await this.abort();
    }
  }

  /** Read the settlement after draining the stream. */
  async usage() {
    return this.#stream.usage();
  }

  /** Release the stream immediately without waiting for more audio. */
  async abort() {
    await this.#stream.abort();
  }
}

/**
 * @template {import("./types").TtsDuplexEvent} [E=import("./types").TtsStreamEvent]
 * @extends {TtsStream<E>}
 */
class TtsDuplexStream extends TtsStream {
  /** @type {import("./native").NativeTtsStream} */ #input;

  /** @param {import("./native").NativeTtsStream} stream */
  constructor(stream) {
    super(stream);
    this.#input = stream;
  }

  /** @param {string} action @param {string} [text] */
  async #command(action, text) {
    try {
      await this.#input.command(action, text);
    } catch (error) {
      throw normalizeProviderError(error);
    }
  }

  /** @param {string} text */
  async append(text) { await this.#command("append", text); }

  /** Queue a Flush. Completion arrives as an event. */
  async flush() { await this.#command("flush"); }

  /** Queue cancellation of the current synthesis context. */
  async cancel() { await this.#command("cancel"); }

  /** Close input and let remaining audio drain. Safe to call twice. */
  async close() { await this.#command("close"); }
}

/**
 * Stream audio for a complete text.
 * @param {string} text
 * @param {import("./types").TtsOptions} options
 */
async function streamSynthesize(text, options) {
  try {
    return new TtsStream(await native._openTtsStream(options, text));
  } catch (error) {
    throw normalizeProviderError(error);
  }
}

/**
 * @overload
 * @param {import("./types").TtsOptions & {options: {require_capabilities: readonly ("duplex"|"flush"|"cancel"|"close")[]}}} options
 * @returns {Promise<TtsDuplexStream>}
 */
/**
 * @overload
 * @param {import("./types").TtsOptions & {options: {require_capabilities: readonly string[]}}} options
 * @returns {Promise<TtsDuplexStream<import("./types").TtsDuplexEvent>>}
 */
/**
 * @overload
 * @param {import("./types").TtsOptions} options
 * @returns {Promise<TtsDuplexStream>}
 */
/** @param {import("./types").TtsOptions} options */
async function startTtsDuplex(options) {
  try {
    return new TtsDuplexStream(await native._openTtsStream(options));
  } catch (error) {
    throw normalizeProviderError(error);
  }
}

/**
 * Realtime ASR session: audio in, events out. `finalize()` asks the provider
 * to finalize what it has heard and keeps the session open; `finish()` closes
 * the input (idempotent); `wait()` resolves when the stream ends and rethrows
 * the first callback exception or a fatal provider error.
 */
class AsrStream {
  /** @type {import("./native").NativeAsrStream} */ #session;
  /** @type {unknown[]} */ #callbackError;

  /**
   * @param {import("./native").NativeAsrStream} session
   * @param {unknown[]} callbackError
   */
  constructor(session, callbackError) {
    this.#session = session;
    this.#callbackError = callbackError;
  }

  /** @param {Uint8Array} audio @returns {Promise<void>} */
  async sendAudio(audio) {
    await this.#session.sendAudio(audio);
  }

  /**
   * Ask the provider to finalize what it has heard so far, keeping the session
   * open. Resolving only means the request was submitted: the provider answers
   * through `onEvent` with a `turn` (after any `stable`), or with a non-fatal
   * `error` whose `operation` is `"finalize"`, after which the stream stays
   * usable. Rejects with a `ProviderError` whose code is `unsupported_option`
   * when the model does not support finalize (nothing is sent), and rejects
   * when the session is already finishing or closed.
   *
   * @returns {Promise<void>}
   */
  async finalize() {
    try {
      await this.#session.finalize();
    } catch (error) {
      throw normalizeProviderError(error);
    }
  }

  /** Abort the session. An active stream reports cancellation through wait(). */
  cancel() {
    this.#session.cancel();
  }

  /** @returns {void} */
  finish() {
    this.#session.finish();
  }

  /** @returns {Promise<void>} */
  async wait() {
    let nativeError;
    try {
      await this.#session.wait();
    } catch (error) {
      nativeError = error;
    }
    if (this.#callbackError.length > 0) {
      throw this.#callbackError[0];
    }
    if (nativeError !== undefined) {
      throw normalizeProviderError(nativeError);
    }
  }
}

/**
 * Open a realtime ASR session. Resolves once the provider acknowledges the
 * start; `onEvent` must be synchronous and return void.
 *
 * @param {import("./types").AsrStreamInput} options
 * @param {(event: import("./types").AsrStreamEvent) => void} onEvent
 * @returns {Promise<AsrStream>}
 */
async function startAsrStream(options, onEvent) {
  /** @type {unknown[]} */
  const callbackError = [];
  /** @type {import("./native").NativeAsrStream | undefined} */
  let session;
  /** @param {import("./types").AsrStreamEvent} event */
  const guardedOnEvent = (event) => {
    if (callbackError.length > 0) {
      return;
    }
    try {
      /** @type {unknown} */
      const result = onEvent(event);
      if (isThenable(result)) {
        Promise.resolve(result).catch(() => {});
        throw new TypeError("onEvent must be synchronous and return void");
      }
    } catch (error) {
      callbackError.push(error);
      if (session !== undefined) {
        session.cancel();
      }
    }
  };
  try {
    session = await native._startAsrStream(options, guardedOnEvent);
  } catch (error) {
    throw normalizeProviderError(error);
  }
  if (callbackError.length > 0) {
    session.cancel();
  }
  return new AsrStream(session, callbackError);
}

/** A lifecycle error with a stable SDK code. */
class RunError extends Error {
  /** @param {string} code @param {string} message */
  constructor(code, message) {
    super(message);
    this.name = "RunError";
    this.code = code;
  }
}

/** @param {unknown} error */
function normalizeRunError(error) {
  const message = error instanceof Error ? error.message : String(error);
  const match = /^__ORCHEST_RUN_ERROR__:([^:]+):([\s\S]*)$/.exec(message);
  return match === null ? error : new RunError(match[1], match[2]);
}

/** A running agent and its single, pull-based event iterator. */
class Run {
  /** @type {import("./native").NativeRun} */ #native;
  #readQueue = Promise.resolve();

  /** @param {import("./native").NativeRun} run */
  constructor(run) {
    this.#native = run;
  }

  [Symbol.asyncIterator]() {
    return this;
  }

  /** @returns {Promise<IteratorResult<import("./types").RuntimeEvent, undefined>>} */
  async next() {
    const pending = this.#readQueue.then(() => this.#native.nextEvent());
    // Submit one native read at a time, even if the caller issues multiple pulls.
    this.#readQueue = pending.then(() => {}, () => {});
    const event = await pending;
    return event == null
      ? { done: true, value: undefined }
      : { done: false, value: event };
  }

  /** @returns {Promise<IteratorReturnResult<undefined>>} */
  async return() {
    await this.close();
    return { done: true, value: undefined };
  }

  /** @param {import("./types").CancelReason} [reason] @param {string} [message] */
  cancel(reason, message) {
    return this.#native.cancel(reason, message);
  }

  /**
   * Answer a pending request on this run.
   * @param {string} requestId
   * @param {import("./types").RequestResponse} payload
   */
  async respond(requestId, payload) {
    try {
      await this.#native.respond(requestId, payload);
    } catch (error) {
      throw normalizeRunError(error);
    }
  }

  /** @param {import("./types").InputRequest} request */
  reliableInput(request) {
    return this.#native.reliableInput(request);
  }

  capabilities() {
    return this.#native.capabilities();
  }

  /**
   * After event EOF, return the root terminal event or durable approval pause.
   * @returns {Promise<import("./types").RunResult>}
   */
  async wait() {
    try {
      return await this.#native.wait();
    } catch (error) {
      throw normalizeRunError(error);
    }
  }

  /** Release the event receiver and wait for active work to finish. */
  async close() {
    await this.#native.close();
  }
}

/** @type {WeakMap<EvidenceStore, import("./native").NativeEvidenceStore>} */
const evidenceStores = new WeakMap();

/** A local store shared by opted-in runs and authorized readers. */
class EvidenceStore {
  /** @private @param {import("./native").NativeEvidenceStore} store */
  constructor(store) {
    evidenceStores.set(this, store);
  }

  /** @param {string} path */
  static async open(path) {
    try {
      return new EvidenceStore(await native._openEvidenceStore(path));
    } catch (error) {
      throw normalizeRunError(error);
    }
  }

  /**
   * @param {string} sqlitePath
   * @param {string} sessionId
   */
  async authorize(sqlitePath, sessionId) {
    try {
      const store = nativeEvidenceStore(this);
      if (store === undefined) throw new TypeError("missing EvidenceStore");
      return new AttemptReader(await store.authorize(sqlitePath, sessionId));
    } catch (error) {
      throw normalizeRunError(error);
    }
  }
}

/** @param {EvidenceStore | undefined} store */
function nativeEvidenceStore(store) {
  if (store == null) return undefined;
  const handle = evidenceStores.get(store);
  if (handle === undefined) throw new TypeError("session.evidence must be an EvidenceStore");
  return handle;
}

/** Metadata reader fixed to one authorized session instance. */
class AttemptReader {
  /** @type {import("./native").NativeAttemptReader} */ #reader;

  /** @param {import("./native").NativeAttemptReader} reader */
  constructor(reader) {
    this.#reader = reader;
  }

  /** @param {string | null} [cursor] @param {number} [limit] */
  async read(cursor, limit = 64) {
    if (cursor != null && typeof cursor !== "string") {
      throw new RunError("evidence_invalid_cursor", "invalid or foreign evidence cursor");
    }
    if (!Number.isInteger(limit) || limit < 1 || limit > 64) {
      throw new RunError("evidence_invalid_page_size", "evidence page size must be from 1 to 64");
    }
    try {
      return await this.#reader.read(cursor ?? undefined, limit);
    } catch (error) {
      throw normalizeRunError(error);
    }
  }

  async revoke() {
    try {
      await this.#reader.revoke();
    } catch (error) {
      throw normalizeRunError(error);
    }
  }
}

/** @typedef {import("./types").LocalSession & { evidence?: EvidenceStore }} SessionOptions */

class Agent extends native.Agent {
  /**
   * Start a run for asynchronous, pull-based event consumption.
   * @param {string} input
   * @param {import("./types").HistoryMessage[]} [messages]
   * @param {SessionOptions} [session]
   */
  async startRun(input, messages, session) {
    try {
      return new Run(await this._startRun(input, messages, session, nativeEvidenceStore(session?.evidence)));
    } catch (error) {
      throw normalizeRunError(error);
    }
  }

  /**
   * Resume a local session, optionally appending a new user turn.
   * @param {SessionOptions} session
   * @param {string} [input]
   */
  async resumeSession(session, input) {
    try {
      return new Run(await this._resumeSession(session, input, nativeEvidenceStore(session?.evidence)));
    } catch (error) {
      throw normalizeRunError(error);
    }
  }

  /** @type {import("./native").Agent["runSync"]} */
  async runSync(input, messages) {
    try {
      return await super.runSync(input, messages);
    } catch (error) {
      throw normalizeRunError(error);
    }
  }

  /** @type {import("./native").Agent["runStream"]} */
  runStream(input, onEvent, messages) {
    try {
      super.runStream(input, onEvent, messages);
    } catch (error) {
      throw normalizeRunError(error);
    }
  }
}

// Explicit `exports.X = ...` assignments: cjs-module-lexer only detects these
// for ESM consumers, so `import { decide } from "orchest-sdk"` works.
/** Read terminal outputs from an authorized SQLite session without resuming it.
 * @param {import("./types").LocalSession} session
 * @param {import("./types").ResultQuery} query
 * @returns {Promise<import("./types").CommittedResults>}
 */
async function readResults(session, query) {
  for (const position of [query.after, query.through]) {
    if (typeof position === "number" && !Number.isSafeInteger(position)) {
      return { kind: "error", error: "invalid" };
    }
  }
  try {
    return JSON.parse(await native.readResults(session, query));
  } catch (error) {
    throw normalizeRunError(error);
  }
}

/** Read a SQLite session without starting a run.
 * @param {import("./types").LocalSession} session
 */
async function inspectSession(session) {
  try {
    return await native.inspectSession(session);
  } catch (error) {
    throw normalizeRunError(error);
  }
}
/** @param {import("./types").LocalSession} session
 * @param {import("./types").InputRequest} request
 */
async function reliableInput(session, request) {
  try {
    return await native.reliableInput(session, request);
  } catch (error) {
    throw normalizeRunError(error);
  }
}
/** @param {import("./types").LocalSession} session
 * @param {import("./types").ApprovalReply} [reply]
 */
async function approvalSession(session, reply) {
  try {
    return await native.approvalSession(session, reply);
  } catch (error) {
    throw normalizeRunError(error);
  }
}
exports.approvalSession = approvalSession;
exports.reliableInput = reliableInput;
exports.inspectSession = inspectSession;
exports.readResults = readResults;
exports.Agent = Agent;
exports.EvidenceStore = EvidenceStore;
exports.Run = Run;
exports.RunError = RunError;
exports.complete = complete;
exports.decide = decide;
exports.generate = generate;
exports.transcribe = transcribe;
exports.ProviderError = ProviderError;
exports.AsrStream = AsrStream;
exports.startAsrStream = startAsrStream;
exports.synthesize = synthesize;
exports.streamSynthesize = streamSynthesize;
exports.startTtsDuplex = startTtsDuplex;
exports.TtsStream = TtsStream;
exports.TtsDuplexStream = TtsDuplexStream;
