//! Runtime event types emitted during agent execution.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::budget::{BudgetConfig, BudgetUsage};
use crate::model::{ModelStreamChunk, OptionAdjustment, StopReason, TokenUsage};
use crate::run::{CancelReason, PendingRequest, RequestId, RequestKind, RequestResolution, RunId};
use crate::tool::async_job::JobStatus;
use crate::tool::{PermissionDecision, ToolCall, ToolError, ToolMetadata};

/// Optional evidence for the caller. Never appended to the agent's messages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case")]
#[non_exhaustive]
pub enum RunDiagnostic {
    Model(crate::model::ModelFailure),
    ToolBatch(ToolBatchFailure),
}

/// Pre-dispatch rejection. The execution flag applies only to this batch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolBatchFailure {
    pub category: ToolBatchRejection,
    /// Zero-based. A turn-wide rejection may have no offending call.
    pub call_index: Option<usize>,
    /// Only a name from the exposed registry, never an unknown model-supplied name.
    pub tool: Option<String>,
    /// A pointer into the registered schema, never the argument object.
    pub schema_path: Option<String>,
    pub executed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ToolBatchRejection {
    StopReasonMismatch,
    ToolChoiceMismatch,
    ParallelNotAllowed,
    MissingId,
    DuplicateId,
    MissingName,
    InvalidArguments,
    InvalidSchema,
    UnavailableTool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub enum ApprovalContext {
    #[default]
    InitialToolCall,
    CommitToolCall {
        draft_tool: String,
    },
    RetryAfterFailure {
        attempt: u32,
        previous_error: ToolError,
    },
}

/// Machine-dispatchable classification of a run failure, carried by
/// [`RuntimeEvent::RunFailed`]. The `error` text remains the human- and
/// model-facing diagnostic; `kind` is what consumers dispatch on. Only
/// categories with a real consumer get their own variant — everything else
/// is [`RunFailureKind::Other`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum RunFailureKind {
    /// The budget guard fired; `error` starts with `"budget_exceeded"`.
    BudgetExceeded,
    /// The run hit `runtime.max_steps`; `error` is `"max_steps_reached"`.
    MaxStepsReached,
    /// Local preflight or the adapter rejected the request's context size.
    ContextWindowExceeded,
    /// Any other failure. Also the serde default for events serialized
    /// before `kind` existed — those carried only the opaque error string.
    #[default]
    Other,
}

/// One increment of an assistant message being streamed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum MessageDelta {
    /// Visible text.
    Text { text: String },
    /// Model reasoning, kept apart from the visible text.
    Thinking { text: String },
    /// A chunk of a tool call's JSON arguments.
    ToolUseArgs { tool_use_id: String, delta: String },
}

impl MessageDelta {
    /// The message-level view of a raw stream chunk, for the chunks that
    /// carry message content.
    pub fn from_stream(chunk: &ModelStreamChunk) -> Option<Self> {
        match chunk {
            ModelStreamChunk::Text { delta } => Some(Self::Text {
                text: delta.clone(),
            }),
            ModelStreamChunk::Thinking { delta } => Some(Self::Thinking {
                text: delta.clone(),
            }),
            ModelStreamChunk::ToolUseArgsChunk { id, delta } => Some(Self::ToolUseArgs {
                tool_use_id: id.clone(),
                delta: delta.clone(),
            }),
            _ => None,
        }
    }
}

/// An event emitted on the run's event stream: run lifecycle, model calls,
/// tool calls, approvals, budget, sub-agents, and steering. Consumers receive
/// these from the `EventReceiver` returned by `AgentRun::start`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub enum RuntimeEvent {
    RunStarted {
        run_id: RunId,
    },

    ModelCallStarted {
        step: u32,
    },
    /// A new attempt starts with a fresh `message_id`, even on a retry of
    /// the same step. Replace any previous preview.
    MessageStarted {
        message_id: String,
        step: u32,
    },
    /// An increment of message `message_id`.
    MessageUpdated {
        message_id: String,
        delta: MessageDelta,
    },
    /// Message `message_id` is complete. `stop_reason` is unset when the
    /// model call failed or was cancelled; `content` is then empty.
    MessageEnded {
        message_id: String,
        content: Vec<crate::model::ContentBlock>,
        stop_reason: Option<StopReason>,
    },
    ModelStreamChunk {
        delta: ModelStreamChunk,
    },
    ModelCallCompleted {
        tokens: TokenUsage,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        option_adjustments: Vec<OptionAdjustment>,
    },
    /// A model call failed with a retryable error and will be retried after
    /// `next_delay`. Subscribers that accumulated partial `ModelStreamChunk`s
    /// from the interrupted attempt must drop that buffer: the retry restarts
    /// the stream from the beginning.
    ModelRetry {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diagnostic: Option<Box<RunDiagnostic>>,
        attempt: u32,
        error: String,
        next_delay: Duration,
    },

    ToolCallStarted {
        tool: String,
        metadata: ToolMetadata,
        input: Value,
    },
    ToolCallUpdate {
        tool: String,
        tool_call_id: String,
        partial: Value,
    },
    ToolCallCompleted {
        tool: String,
        output: Value,
        duration: Duration,
    },
    ToolCallFailed {
        tool: String,
        error: ToolError,
    },
    ToolCallRetry {
        tool: String,
        attempt: u32,
        previous_error: ToolError,
        next_delay: Duration,
    },
    ToolCallBatchStarted {
        batch_id: String,
        tool_count: usize,
    },
    ToolCallBatchItemStarted {
        batch_id: String,
        tool: String,
        requested_order: usize,
    },
    ToolCallBatchItemCompleted {
        batch_id: String,
        tool: String,
        requested_order: usize,
        completion_order: usize,
    },

    AsyncToolStarted {
        tool: String,
        job_id: String,
    },
    AsyncToolProgress {
        tool: String,
        job_id: String,
        status: JobStatus,
    },
    AsyncToolCompleted {
        tool: String,
        job_id: String,
        output: Value,
        elapsed: Duration,
    },

    SkillContentRead {
        skill_name: String,
        file: String,
        tokens: u32,
    },

    /// The permission decision point ruled on a tool call: allowed, asked
    /// (an `ApprovalRequested` follows) or denied (the call gets a
    /// `PERMISSION_DENIED` result).
    PermissionDecided {
        tool_call_id: String,
        tool: String,
        decision: PermissionDecision,
    },
    /// The run opened a blocking request and waits for the host to answer
    /// it with [`RunHandle::respond`](crate::run::RunHandle::respond).
    RequestOpened {
        request: PendingRequest,
    },
    /// Ledger: the tool call is about to be dispatched to its tool.
    ToolDispatched {
        tool_use_id: String,
        tool_name: String,
    },
    /// Ledger: the tool call has a recorded result. `error_code` is the
    /// result's error code when it is an error (including the closures
    /// `TOOL_OUTCOME_UNKNOWN`, `TOOL_NOT_STARTED`,
    /// `TOOL_ABORTED_BEFORE_DISPATCH`).
    ToolSettled {
        tool_use_id: String,
        is_error: bool,
        error_code: Option<String>,
    },
    /// A tool call waits for approval under request `request_id`. Answer it
    /// with [`RunHandle::respond`](crate::run::RunHandle::respond).
    ApprovalRequested {
        request_id: RequestId,
        kind: RequestKind,
        payload: Value,
        tool_call: ToolCall,
        #[serde(default)]
        context: ApprovalContext,
    },
    ApprovalGranted {
        request_id: RequestId,
        tool_call: ToolCall,
        #[serde(default)]
        context: ApprovalContext,
    },
    /// The approval ended without being granted: denied, withdrawn, timed out
    /// or cancelled (see the matching `RequestResolved`).
    ApprovalDenied {
        request_id: RequestId,
        tool_call: ToolCall,
        #[serde(default)]
        context: ApprovalContext,
    },
    /// A blocking request ended.
    RequestResolved {
        request_id: RequestId,
        kind: RequestKind,
        resolution: RequestResolution,
    },

    BudgetWarning {
        used: BudgetUsage,
        limit: BudgetConfig,
    },
    RuntimeWarning {
        message: String,
    },
    SkillMissingCapabilities {
        skill_name: String,
    },
    SkillLoadWarning {
        path: String,
        reason: String,
    },
    ContextCompacted {
        removed_messages: usize,
        summary_tokens: u32,
    },

    SubAgentStarted {
        parent_run_id: RunId,
        child_run_id: RunId,
        config_summary: Value,
    },
    SubAgentCompleted {
        child_run_id: RunId,
        output: Value,
        budget_used: BudgetUsage,
    },
    SubAgentFailed {
        child_run_id: RunId,
        error: String,
    },

    ChildRunEvent {
        child_run_id: RunId,
        run_depth: u32,
        event: Box<RuntimeEvent>,
    },
    SubAgentEvent {
        parent_run_id: RunId,
        child_run_id: RunId,
        event: Box<RuntimeEvent>,
    },

    HookPanicked {
        hook_name: String,
        message: String,
    },

    AgentUpdated {
        previous_agent: String,
        new_agent: String,
    },

    /// One or more events were not delivered to a subscriber under
    /// backpressure. Secondary subscribers receive this on their own channel
    /// once capacity frees (coalesced); the primary also observes a mirror
    /// for operator visibility. Missed payloads are not replayed — see
    /// [`deliver_to_subscribers`] recovery contract.
    EventsDropped {
        subscriber_id: u64,
        count: u64,
        /// Inclusive start of the lost delivery-sequence range. `0` when
        /// unknown (legacy events deserialized without this field).
        #[serde(default)]
        from_seq: u64,
        /// Inclusive end of the lost delivery-sequence range. `0` when
        /// unknown (legacy events deserialized without this field).
        #[serde(default)]
        to_seq: u64,
    },

    RunRestarted {
        attempt: u32,
    },

    /// The run finished normally. Output is text by default or a validated
    /// object when the caller configured a result schema.
    ///
    /// `stop_reason` carries the model's stop reason for the completing turn:
    /// [`StopReason::EndTurn`] means the output is complete, while
    /// [`StopReason::MaxTokens`] means the model hit the token cap and
    /// `output` is **truncated**. Consumers must read this marker before
    /// treating `output` as final: on truncation, decide whether to continue
    /// generation (ask the model to keep writing), retry with a larger token
    /// budget, or surface an error. Persisting truncated output as-is (e.g.
    /// half-written HTML) is the failure mode this field exists to prevent.
    RunCompleted {
        output: Value,
        /// Why the completing model call stopped. Defaults to
        /// [`StopReason::EndTurn`] when deserializing events emitted before
        /// this field existed (they only distinguished normal completion).
        #[serde(default = "default_run_completed_stop_reason")]
        stop_reason: StopReason,
    },
    RunFailed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diagnostic: Option<Box<RunDiagnostic>>,
        error: String,
        /// Structured failure category for machine dispatch. Defaults to
        /// [`RunFailureKind::Other`] when deserializing events emitted before
        /// this field existed (they carried only the opaque error string).
        #[serde(default)]
        kind: RunFailureKind,
    },
    /// The run stopped before finishing. `cancel_reason` is set when it was
    /// cancelled (through its handle, a watcher or its parent) and unset when
    /// the supervisor gave up on a crashed worker.
    RunAborted {
        reason: Option<String>,
        #[serde(default)]
        cancel_reason: Option<CancelReason>,
    },
    /// The run's [`ProcessTerminator`](crate::run::ProcessTerminator) was
    /// asked to stop the run's external processes on cancellation:
    /// `terminated` processes were signalled, or `error` says why it failed.
    ProcessesTerminated {
        terminated: Option<usize>,
        error: Option<String>,
    },
}

/// Serde default for `RunCompleted::stop_reason` on events serialized before
/// the field existed: those only distinguished normal completion, so
/// `EndTurn` (not truncated) is the faithful reading.
fn default_run_completed_stop_reason() -> StopReason {
    StopReason::EndTurn
}

/// Coalesced secondary loss awaiting delivery on that subscriber's channel.
///
/// State is O(1) per subscriber: a count and inclusive sequence bounds. It
/// cannot grow with the number of lost events.
#[derive(Debug, Default)]
struct PendingLoss {
    count: u64,
    from_seq: u64,
    to_seq: u64,
}

/// One fan-out slot in a run's event subscriber list.
///
/// Index `0` is always the primary receiver (lossless: awaited send).
/// Remaining slots are secondary watcher / `subscribe_events` channels that
/// use non-blocking delivery with coalesced [`RuntimeEvent::EventsDropped`]
/// recovery signals.
///
/// # Recovery contract (SB-5 / #252)
///
/// Secondary delivery is lossy under backpressure so a slow watcher cannot
/// stall the run. When a secondary `try_send` fails:
///
/// 1. **Observe** — the loss is recorded with stable metadata
///    (`subscriber_id`, coalesced `count`, `from_seq`..=`to_seq`) and, once
///    the secondary channel has capacity, an `EventsDropped` is delivered on
///    *that same channel* before the next accepted event. A mirror signal is
///    also offered to the primary (best-effort) for operators.
/// 2. **Bounded failure** — lost event *payloads* are not retained or
///    replayed. The gap is permanent for content recovery; only the loss
///    signal is guaranteed once capacity frees.
/// 3. **Continue or resubscribe** — after observing `EventsDropped`, keep
///    consuming for subsequent FIFO events, or call
///    [`crate::run::RunHandle::subscribe_events`] /
///    [`crate::run::RunHandle::attach_watcher`] for a fresh channel that sees
///    only future events.
///
/// The primary is lossless: delivery waits for capacity, so a slow primary
/// receiver slows the run down (see [`crate::run::delivery`]). Recovery state per secondary is a fixed-size
/// pending counter (cannot grow without bound).
///
/// Flushing a pending `EventsDropped` consumes one channel slot before the
/// next event is offered. Subscribers that want the resumed event to land in
/// the same delivery should leave at least two free slots (or drain before the
/// runtime offers the next event).
/// Observes secondary deliveries so multi-watcher action arbitration can gate
/// on the exact cohort that received each fan-out (SB-7 / #254).
///
/// Implemented by the run supervisor's action arbitrator. Non-watcher
/// secondaries (`subscribe_events`) leave this unset.
pub trait FanoutWaveBus: Send + Sync {
    /// Record that a fan-out event is about to be enqueued for this watcher.
    /// Must be called *before* `try_send` so a woken receiver always finds a ticket.
    fn push_wave_ticket(&self, watcher_index: usize, fanout_seq: u64);
    /// Record that a per-subscriber signal is about to be enqueued.
    fn push_signal_ticket(&self, watcher_index: usize);
    /// Drop the most recent ticket if the corresponding `try_send` failed.
    fn rollback_last_ticket(&self, watcher_index: usize);
    /// All secondary offers for this fan-out sequence have finished; the cohort
    /// membership for `fanout_seq` is now final.
    fn seal_wave(&self, fanout_seq: u64);
}

#[derive(Clone)]
pub struct EventSink {
    tx: mpsc::Sender<RuntimeEvent>,
    subscriber_id: u64,
    next_seq: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// `None` for the primary slot (index 0).
    pending: Option<std::sync::Arc<std::sync::Mutex<PendingLoss>>>,
    /// Watcher arbitration bus; `None` for primary and non-watcher secondaries.
    wave_bus: Option<std::sync::Arc<dyn FanoutWaveBus>>,
    /// Registration index among watchers when `wave_bus` is set.
    watcher_index: Option<usize>,
}

impl EventSink {
    /// Build the primary (index 0) sink sharing a run-scoped sequence counter.
    pub fn primary(
        tx: mpsc::Sender<RuntimeEvent>,
        next_seq: std::sync::Arc<std::sync::atomic::AtomicU64>,
    ) -> Self {
        Self {
            tx,
            subscriber_id: 0,
            next_seq,
            pending: None,
            wave_bus: None,
            watcher_index: None,
        }
    }

    /// Build a secondary sink. `subscriber_id` should match the fan-out index
    /// at registration time (stable for the life of this subscription).
    pub fn secondary(
        tx: mpsc::Sender<RuntimeEvent>,
        subscriber_id: u64,
        next_seq: std::sync::Arc<std::sync::atomic::AtomicU64>,
    ) -> Self {
        Self {
            tx,
            subscriber_id,
            next_seq,
            pending: Some(std::sync::Arc::new(std::sync::Mutex::new(
                PendingLoss::default(),
            ))),
            wave_bus: None,
            watcher_index: None,
        }
    }

    /// Secondary sink participating in multi-watcher action arbitration.
    pub fn secondary_with_wave(
        tx: mpsc::Sender<RuntimeEvent>,
        subscriber_id: u64,
        next_seq: std::sync::Arc<std::sync::atomic::AtomicU64>,
        wave_bus: std::sync::Arc<dyn FanoutWaveBus>,
        watcher_index: usize,
    ) -> Self {
        Self {
            tx,
            subscriber_id,
            next_seq,
            pending: Some(std::sync::Arc::new(std::sync::Mutex::new(
                PendingLoss::default(),
            ))),
            wave_bus: Some(wave_bus),
            watcher_index: Some(watcher_index),
        }
    }

    /// Shared run-scoped sequence allocator used by this fan-out.
    pub fn sequence_counter(&self) -> std::sync::Arc<std::sync::atomic::AtomicU64> {
        std::sync::Arc::clone(&self.next_seq)
    }

    /// Borrow the underlying channel sender (hooks / primary-only paths).
    pub fn sender(&self) -> &mpsc::Sender<RuntimeEvent> {
        &self.tx
    }

    fn alloc_seq(&self) -> u64 {
        self.next_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    fn record_pending_locked(pending: &mut PendingLoss, seq: u64) {
        if pending.count == 0 {
            pending.from_seq = seq;
        }
        pending.count = pending.count.saturating_add(1);
        pending.to_seq = seq;
    }

    /// Offer one event to this secondary sink. Returns `true` when a loss was
    /// recorded (channel full).
    fn offer_secondary(&self, event: RuntimeEvent, seq: u64) -> bool {
        let Some(pending_mtx) = &self.pending else {
            return false;
        };
        let mut pending = pending_mtx
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if pending.count > 0 {
            let signal = RuntimeEvent::EventsDropped {
                subscriber_id: self.subscriber_id,
                count: pending.count,
                from_seq: pending.from_seq,
                to_seq: pending.to_seq,
            };
            // Push the ticket *before* try_send so a woken receiver cannot
            // observe the message without a matching ticket (SB-7 race).
            if let (Some(bus), Some(idx)) = (&self.wave_bus, self.watcher_index) {
                bus.push_signal_ticket(idx);
            }
            match self.tx.try_send(signal) {
                Ok(()) => {
                    pending.count = 0;
                    pending.from_seq = 0;
                    pending.to_seq = 0;
                }
                Err(mpsc::error::TrySendError::Full(_)) => {
                    // Roll back the speculative signal ticket.
                    if let (Some(bus), Some(idx)) = (&self.wave_bus, self.watcher_index) {
                        bus.rollback_last_ticket(idx);
                    }
                    Self::record_pending_locked(&mut pending, seq);
                    return true;
                }
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    if let (Some(bus), Some(idx)) = (&self.wave_bus, self.watcher_index) {
                        bus.rollback_last_ticket(idx);
                    }
                    return false;
                }
            }
        }

        if let (Some(bus), Some(idx)) = (&self.wave_bus, self.watcher_index) {
            bus.push_wave_ticket(idx, seq);
        }
        match self.tx.try_send(event) {
            Ok(()) => false,
            Err(mpsc::error::TrySendError::Full(_)) => {
                if let (Some(bus), Some(idx)) = (&self.wave_bus, self.watcher_index) {
                    bus.rollback_last_ticket(idx);
                }
                Self::record_pending_locked(&mut pending, seq);
                true
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                if let (Some(bus), Some(idx)) = (&self.wave_bus, self.watcher_index) {
                    bus.rollback_last_ticket(idx);
                }
                false
            }
        }
    }
}

impl std::fmt::Debug for EventSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventSink")
            .field("subscriber_id", &self.subscriber_id)
            .field("watcher_index", &self.watcher_index)
            .field("has_wave_bus", &self.wave_bus.is_some())
            .field("has_pending", &self.pending.is_some())
            .finish()
    }
}

/// Deliver a runtime event to a subscriber list using the public fan-out contract:
///
/// - index `0` is the primary event receiver — awaited send, never dropped;
/// - remaining subscribers are attached watcher channels — non-blocking
///   `try_send` with coalesced [`RuntimeEvent::EventsDropped`] recovery on
///   the affected secondary (see [`EventSink`] recovery contract).
///
/// Each event is offered at most once per subscriber, preserving primary
/// order. Tools that forward nested child events should call
/// [`crate::tool::ToolContext::emit_event`], which uses this helper so
/// attached watchers observe the same stream as the primary receiver.
pub async fn deliver_to_subscribers(subscribers: &[EventSink], event: RuntimeEvent) {
    deliver_with(subscribers, || event.clone()).await;
}

// Construct each copy at the point of enqueue. The primary and loss reports
// can suspend delivery; a previously valid payload can expire while waiting.
pub(crate) async fn deliver_with(subscribers: &[EventSink], event: impl Fn() -> RuntimeEvent) {
    let seq = subscribers.first().map(EventSink::alloc_seq).unwrap_or(0);

    if let Some(primary) = subscribers.first() {
        if let Ok(permit) = primary.tx.reserve().await {
            permit.send(event());
        }
    }

    let mut wave_bus_to_seal: Option<std::sync::Arc<dyn FanoutWaveBus>> = None;
    for sink in subscribers.iter().skip(1) {
        let lost = sink.offer_secondary(event(), seq);
        if !lost {
            if let Some(bus) = sink.wave_bus.as_ref() {
                wave_bus_to_seal = Some(std::sync::Arc::clone(bus));
            }
        } else {
            crate::telemetry::record_event_drop("secondary", 1);
            if let Some(primary) = subscribers.first() {
                let _ = primary
                    .tx
                    .send(RuntimeEvent::EventsDropped {
                        subscriber_id: sink.subscriber_id,
                        count: 1,
                        from_seq: seq,
                        to_seq: seq,
                    })
                    .await;
            }
        }
    }
    if let Some(bus) = wave_bus_to_seal {
        bus.seal_wave(seq);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn skill_load_warning_round_trips_through_serde() {
        let event = RuntimeEvent::SkillLoadWarning {
            path: "skills/bad/SKILL.md".to_string(),
            reason: "invalid frontmatter YAML: missing field `name`".to_string(),
        };

        let serialized = serde_json::to_string(&event).expect("serialize event");
        let deserialized: RuntimeEvent =
            serde_json::from_str(&serialized).expect("deserialize event");

        match deserialized {
            RuntimeEvent::SkillLoadWarning { path, reason } => {
                assert_eq!(path, "skills/bad/SKILL.md");
                assert!(reason.contains("invalid frontmatter YAML"));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn sub_agent_event_round_trips_through_serde() {
        let parent_run_id = RunId::new();
        let child_run_id = RunId::new();
        let event = RuntimeEvent::SubAgentEvent {
            parent_run_id,
            child_run_id,
            event: Box::new(RuntimeEvent::RunCompleted {
                output: json!("done"),
                stop_reason: StopReason::EndTurn,
            }),
        };

        let serialized = serde_json::to_string(&event).expect("serialize event");
        let deserialized: RuntimeEvent =
            serde_json::from_str(&serialized).expect("deserialize event");

        match deserialized {
            RuntimeEvent::SubAgentEvent {
                parent_run_id: parent,
                child_run_id: child,
                event,
            } => {
                assert_eq!(parent, parent_run_id);
                assert_eq!(child, child_run_id);
                assert!(matches!(
                    event.as_ref(),
                    RuntimeEvent::RunCompleted { output, .. } if output == "done"
                ));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn run_completed_stop_reason_round_trips_through_serde() {
        let event = RuntimeEvent::RunCompleted {
            output: json!("cut off"),
            stop_reason: StopReason::MaxTokens,
        };

        let value = serde_json::to_value(&event).expect("serialize event");
        assert_eq!(
            value,
            json!({"RunCompleted": {"output": "cut off", "stop_reason": "MaxTokens"}})
        );
        let deserialized: RuntimeEvent = serde_json::from_value(value).expect("deserialize event");
        assert!(matches!(
            deserialized,
            RuntimeEvent::RunCompleted {
                stop_reason: StopReason::MaxTokens,
                ..
            }
        ));
    }

    #[test]
    fn run_completed_without_stop_reason_deserializes_as_end_turn() {
        // Events serialized before the stop_reason field existed carry only
        // `output`; they must still deserialize (serde default).
        let legacy = json!({"RunCompleted": {"output": "done"}});
        let event: RuntimeEvent = serde_json::from_value(legacy).expect("deserialize legacy event");

        match event {
            RuntimeEvent::RunCompleted {
                output,
                stop_reason,
            } => {
                assert_eq!(output, json!("done"));
                assert_eq!(stop_reason, StopReason::EndTurn);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn run_failed_kind_round_trips_through_serde() {
        let event = RuntimeEvent::RunFailed {
            error: "budget_exceeded: TokenLimit".to_string(),
            kind: RunFailureKind::BudgetExceeded,
            diagnostic: None,
        };

        let value = serde_json::to_value(&event).expect("serialize event");
        assert_eq!(
            value,
            json!({"RunFailed": {"error": "budget_exceeded: TokenLimit", "kind": "BudgetExceeded"}})
        );
        let deserialized: RuntimeEvent = serde_json::from_value(value).expect("deserialize event");
        assert!(matches!(
            deserialized,
            RuntimeEvent::RunFailed {
                kind: RunFailureKind::BudgetExceeded,
                ..
            }
        ));
    }

    #[test]
    fn run_failed_without_kind_deserializes_as_other() {
        // Events serialized before the kind field existed carry only `error`;
        // they must still deserialize (serde default).
        let legacy = json!({"RunFailed": {"error": "provider exploded"}});
        let event: RuntimeEvent = serde_json::from_value(legacy).expect("deserialize legacy event");

        match event {
            RuntimeEvent::RunFailed {
                error,
                kind,
                diagnostic,
            } => {
                assert!(diagnostic.is_none());
                assert_eq!(error, "provider exploded");
                assert_eq!(kind, RunFailureKind::Other);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn events_dropped_without_seq_deserializes_as_zero() {
        let legacy = json!({"EventsDropped": {"subscriber_id": 2, "count": 4}});
        let event: RuntimeEvent =
            serde_json::from_value(legacy).expect("deserialize legacy EventsDropped");
        match event {
            RuntimeEvent::EventsDropped {
                subscriber_id,
                count,
                from_seq,
                to_seq,
            } => {
                assert_eq!(subscriber_id, 2);
                assert_eq!(count, 4);
                assert_eq!(from_seq, 0);
                assert_eq!(to_seq, 0);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn secondary_saturation_delivers_coalesced_loss_then_resumes() {
        let next_seq = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1));
        // Large primary capacity so mirror EventsDropped signals never block delivery.
        let (primary_tx, mut primary_rx) = mpsc::channel(64);
        // Capacity 2: leaves room to flush EventsDropped and the next event together
        // after the buffered prefixes are drained (capacity 1 would re-lose the
        // resumed event immediately after the loss signal).
        let (secondary_tx, mut secondary_rx) = mpsc::channel(2);
        let sinks = vec![
            EventSink::primary(primary_tx, std::sync::Arc::clone(&next_seq)),
            EventSink::secondary(secondary_tx, 1, std::sync::Arc::clone(&next_seq)),
        ];

        for step in 1..=5u32 {
            deliver_to_subscribers(&sinks, RuntimeEvent::ModelCallStarted { step }).await;
        }

        let mut primary_started = 0u32;
        let mut primary_drop_mirrors = 0u64;
        while let Ok(event) = primary_rx.try_recv() {
            match event {
                RuntimeEvent::ModelCallStarted { .. } => primary_started += 1,
                RuntimeEvent::EventsDropped {
                    subscriber_id: 1, ..
                } => primary_drop_mirrors += 1,
                other => panic!("unexpected primary event: {other:?}"),
            }
        }
        assert_eq!(primary_started, 5);
        assert!(primary_drop_mirrors >= 1);

        let first = secondary_rx.try_recv().expect("buffered event 1");
        let second = secondary_rx.try_recv().expect("buffered event 2");
        assert!(matches!(first, RuntimeEvent::ModelCallStarted { step: 1 }));
        assert!(matches!(second, RuntimeEvent::ModelCallStarted { step: 2 }));

        // Channel empty; pending loss still recorded. Next offer flushes the
        // coalesced signal then delivers the new event.
        deliver_to_subscribers(&sinks, RuntimeEvent::ModelCallStarted { step: 6 }).await;

        let loss = secondary_rx
            .try_recv()
            .expect("coalesced EventsDropped should flush before the resumed event");
        match loss {
            RuntimeEvent::EventsDropped {
                subscriber_id,
                count,
                from_seq,
                to_seq,
            } => {
                assert_eq!(subscriber_id, 1);
                assert!(
                    count >= 3,
                    "expected coalesced loss count >= 3, got {count}"
                );
                assert!(from_seq >= 1);
                assert!(to_seq >= from_seq);
            }
            other => panic!("expected EventsDropped, got {other:?}"),
        }

        let resumed = secondary_rx
            .try_recv()
            .expect("resumed event after loss signal");
        assert!(matches!(
            resumed,
            RuntimeEvent::ModelCallStarted { step: 6 }
        ));
    }

    #[tokio::test]
    async fn secondary_no_drop_preserves_fifo() {
        let next_seq = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1));
        let (primary_tx, mut primary_rx) = mpsc::channel(32);
        let (secondary_tx, mut secondary_rx) = mpsc::channel(32);
        let sinks = vec![
            EventSink::primary(primary_tx, std::sync::Arc::clone(&next_seq)),
            EventSink::secondary(secondary_tx, 1, next_seq),
        ];

        for step in 1..=8u32 {
            deliver_to_subscribers(&sinks, RuntimeEvent::ModelCallStarted { step }).await;
        }

        let mut primary_steps = Vec::new();
        while let Ok(RuntimeEvent::ModelCallStarted { step }) = primary_rx.try_recv() {
            primary_steps.push(step);
        }
        let mut secondary_steps = Vec::new();
        while let Ok(RuntimeEvent::ModelCallStarted { step }) = secondary_rx.try_recv() {
            secondary_steps.push(step);
        }
        assert_eq!(primary_steps, (1..=8).collect::<Vec<_>>());
        assert_eq!(secondary_steps, primary_steps);
        assert!(primary_rx.try_recv().is_err());
        assert!(secondary_rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn pending_loss_state_stays_bounded_under_sustained_saturation() {
        let next_seq = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1));
        // Drain primary in the background so mirror signals never fill it and
        // trip the primary delivery timeout (which would make this test slow).
        let (primary_tx, mut primary_rx) = mpsc::channel(32);
        tokio::spawn(async move { while primary_rx.recv().await.is_some() {} });
        let (secondary_tx, secondary_rx) = mpsc::channel(1);
        let sinks = vec![
            EventSink::primary(primary_tx, std::sync::Arc::clone(&next_seq)),
            EventSink::secondary(secondary_tx, 1, next_seq),
        ];

        // Fill secondary, then lose many events without draining.
        deliver_to_subscribers(&sinks, RuntimeEvent::ModelCallStarted { step: 1 }).await;
        for step in 2..=200u32 {
            deliver_to_subscribers(&sinks, RuntimeEvent::ModelCallStarted { step }).await;
        }

        let pending = sinks[1]
            .pending
            .as_ref()
            .expect("secondary has pending slot")
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        // O(1) state: only count + bounds, not one record per lost event.
        assert_eq!(
            std::mem::size_of_val(&*pending),
            std::mem::size_of::<PendingLoss>()
        );
        assert!(pending.count >= 199);
        assert!(pending.from_seq > 0);
        assert!(pending.to_seq >= pending.from_seq);
        // Hold receiver so the channel stays alive through the asserts.
        drop(secondary_rx);
    }
}
