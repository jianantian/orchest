//! Tool trait, types, and submodules for all tool implementations.

pub mod agent_as_tool;
pub mod async_job;
pub mod builtin;
pub mod code_exec;
pub mod error;
pub mod handoff_tool;
pub mod in_process;
pub mod mcp;
pub mod metadata;
pub mod policy;
pub mod registry;
pub mod sandbox;
pub mod search;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::model::Message;
use async_job::JobHandle;

pub use crate::model::{JsonSchema, ToolDef};
pub use agent_as_tool::ContextMode;
pub use error::{
    ErrorKind, RetryHint, ToolError, PERMISSION_DENIED, TOOL_ABORTED_BEFORE_DISPATCH,
    TOOL_NOT_STARTED, TOOL_OUTCOME_UNKNOWN,
};
pub use metadata::{
    CostHint, ToolEffect, ToolEffects, ToolExecutionMode, ToolMetadata, ToolParallelism, ToolSource,
};
pub use policy::{
    grant_key, DecisionBasis, PermissionAction, PermissionCall, PermissionDecision,
    PermissionPolicy, PermissionRule, PermissionSubject,
};
pub use sandbox::{Enforcement, EnforcementFacts, ExecutionBackend};

/// A capability the model can invoke: name, schemas, metadata, and an async
/// `execute`. Implement this trait (or use `InProcessTool`) and register the
/// `Arc<dyn Tool>` into a [`ToolRegistry`](registry::ToolRegistry).
#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn input_schema(&self) -> &JsonSchema;
    fn output_schema(&self) -> Option<&JsonSchema>;
    fn metadata(&self) -> &ToolMetadata;
    async fn execute(&self, input: Value, ctx: &ToolContext) -> Result<ToolOutput, ToolError>;
    /// Execute this tool once with a throwaway [`ToolContext::oneshot()`]
    /// context. This is the zero-boilerplate entry point for calling a tool
    /// outside any run — and for tests — when the caller has no run state to
    /// thread through. Inside a run the runtime builds the real context and
    /// calls [`Tool::execute`] directly; do not use this there.
    ///
    /// `ToolContext::oneshot()` has empty `parent_messages`. An AgentAsTool
    /// configured with [`agent_as_tool::ContextMode::Fork`] therefore returns
    /// `EMPTY_PARENT_CONTEXT` here; use [`agent_as_tool::ContextMode::Fresh`]
    /// (or supply a real parent history via [`Tool::execute`]) instead
    /// (issue #257).
    async fn call_oneshot(&self, input: Value) -> Result<ToolOutput, ToolError> {
        self.execute(input, &ToolContext::oneshot()).await
    }
    fn needs_parent_context(&self) -> bool {
        false
    }
    /// The commands and paths `input` acts on, for permission rules. The
    /// default reads well-known keys ([`PermissionSubject::from_input`]);
    /// override it when the tool's input names them differently.
    fn permission_subject(&self, input: &Value) -> PermissionSubject {
        PermissionSubject::from_input(input)
    }
    /// Whether a cancellation may drop a call of this tool mid-flight. The
    /// default allows it for tools without side effects; a tool with side
    /// effects runs to completion and its result is recorded. The host can
    /// override it per tool ([`RuntimeConfig::interruptible`]).
    ///
    /// [`RuntimeConfig::interruptible`]: crate::run::RuntimeConfig::interruptible
    fn interruptible(&self) -> bool {
        !self.metadata().effects.has_side_effects()
    }
}

#[derive(Debug)]
#[non_exhaustive]
pub enum ToolOutput {
    Immediate(Value),
    /// The host tool has committed this result and proposes ending the run.
    /// Expose this choice in the tool's own input schema and only return it
    /// after checking the actual delivery. Ordinary calls use `Immediate`.
    ///
    /// Exactly one proposal in a successful synchronous batch can finish the
    /// run. A rewritten receipt, truncation or invalid root output leaves the
    /// receipts available for another model turn. No tool name or JSON field
    /// has implicit control semantics.
    Complete {
        /// Ordinary tool result for the event, history and any further turn.
        receipt: Value,
        /// Host-approved root text or an object matching the run's result
        /// schema. Tool hooks see the receipt only. Validate this output in
        /// the host before returning it, even if the receipt is safe.
        output: Value,
    },
    /// `model_output` is what the model sees as the tool result.
    /// `details` is the full structured payload forwarded to events.
    /// `external_usage` carries child-run budget consumed by this call so
    /// the parent `BudgetGuard` can account for it.
    Structured {
        model_output: Value,
        details: Value,
        external_usage: Option<crate::budget::BudgetUsage>,
    },
    AsyncJob(JobHandle),
    Handoff(Box<crate::handoff::HandoffResult>),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Approval {
    Never,
    #[default]
    WhenRisky,
    Always,
}

#[derive(Debug, Clone)]
pub struct ToolContext {
    pub run_id: crate::run::RunId,
    pub run_depth: u32,
    pub tool_call_id: String,
    pub event_tx: Option<mpsc::Sender<crate::events::RuntimeEvent>>,
    pub webhook_base_url: Option<String>,
    /// Shared request bus for the entire run tree; delegated child runs raise
    /// their requests on it, so the parent's RunHandle answers them by id.
    pub request_bus: crate::run::RequestBus,
    /// Shared delegated-child registry for the run tree; AgentAsTool registers
    /// each child so the supervisor [`crate::run::RunHandle`] can resolve it.
    pub child_registry: crate::run::handle::ChildRunRegistry,
    /// Remaining budget in the parent run at the time this tool is called.
    /// AgentAsTool uses this to cap the child run so it cannot exceed what
    /// the parent has left.
    pub remaining_budget: crate::budget::BudgetConfig,
    /// Parent run's message history; supplied when AgentAsTool uses
    /// [`agent_as_tool::ContextMode::Fork`].
    ///
    /// Under normal AgentAsTool delegation the run actor clones `state.messages`
    /// here whenever [`Tool::needs_parent_context`] is true, so the slice is
    /// non-empty (at least system prompt + user input). [`Self::oneshot`] and
    /// hand-built contexts leave this empty; combining that with
    /// `ContextMode::Fork` yields the stable `EMPTY_PARENT_CONTEXT` error —
    /// defensive for misuse, not a supported public empty-parent Fork path
    /// (issue #257).
    pub parent_messages: Vec<Message>,
    /// Snapshot of all event subscribers at tool-call construction time.
    /// Index 0 is the primary event receiver; remaining entries are attached
    /// watcher channels. Used by [`ToolContext::emit_event`] to fan out
    /// tool-originated events (including forwarded child lifecycle/runtime
    /// events) without duplicating delivery on the primary receiver.
    ///
    /// Empty when only [`Self::event_tx`] is set (oneshot / unit tests):
    /// [`Self::emit_event`] then falls back to `event_tx` alone.
    pub event_subs: Vec<crate::events::EventSink>,
    /// The run's cancellation token. A tool that keeps working after it is
    /// cancelled (a non-interruptible one) can watch it to stop early.
    pub cancel: crate::run::CancelToken,
}

impl ToolContext {
    /// Build a throwaway context with trivial values for a one-shot tool call
    /// outside any run: a fresh [`RunId`](crate::run::RunId), `run_depth` 0, a
    /// synthesized unique `tool_call_id`, no event channel, no webhook base
    /// URL, a default [`RequestBus`](crate::run::RequestBus), the default
    /// budget, and no parent messages.
    ///
    /// Intended for driving a tool's `execute` directly from code that is not
    /// inside a run (e.g. an application calling a subagent tool once) and for
    /// tests — callers no longer need to know which fields are safe to fake.
    /// Inside a run the runtime constructs the real context; do not use this
    /// there. When a call site needs one real field (typically an event
    /// channel), override it with struct-update syntax:
    /// `ToolContext { event_tx: Some(tx), ..ToolContext::oneshot() }`.
    ///
    /// Empty `parent_messages` means AgentAsTool +
    /// [`agent_as_tool::ContextMode::Fork`] fails with `EMPTY_PARENT_CONTEXT`
    /// rather than inheriting nothing — that combination is not a supported
    /// public empty-parent Fork scenario (issue #257). Prefer
    /// [`agent_as_tool::ContextMode::Fresh`] for oneshot sub-agent calls.
    ///
    /// [`Tool::call_oneshot`] wraps this for the common case of no overrides.
    pub fn oneshot() -> Self {
        let run_id = crate::run::RunId::new();
        Self {
            run_id,
            run_depth: 0,
            tool_call_id: format!("oneshot-{run_id}"),
            event_tx: None,
            webhook_base_url: None,
            request_bus: crate::run::RequestBus::default(),
            child_registry: crate::run::ChildRunRegistry::default(),
            remaining_budget: crate::budget::BudgetConfig::default(),
            parent_messages: vec![],
            event_subs: vec![],
            cancel: crate::run::CancelToken::new(),
        }
    }

    /// Emit a runtime event through the documented subscriber contract.
    ///
    /// When [`Self::event_subs`] is non-empty (the normal in-run path), the
    /// event is delivered once to the primary receiver and to every attached
    /// watcher subscription known when this tool call started — the same
    /// fan-out the run actor uses for its own events. When `event_subs` is
    /// empty, falls back to a single send on [`Self::event_tx`] for oneshot
    /// and test contexts that only wire a primary channel.
    pub async fn emit_event(&self, event: crate::events::RuntimeEvent) {
        if !self.event_subs.is_empty() {
            crate::events::deliver_to_subscribers(&self.event_subs, event).await;
        } else if let Some(tx) = &self.event_tx {
            let _ = tx.send(event).await;
        }
    }

    /// Asks the host a question of a host-defined `kind` (a plan to accept,
    /// a choice to make, ...) on the run tree's request channel, and waits
    /// for the answer, `timeout`, or the run's cancellation, whichever comes
    /// first. The request is reported as `RequestOpened` / `RequestResolved`
    /// and answered with [`RunHandle::respond`](crate::run::RunHandle::respond)
    /// like any other; only an approving or answering response counts as
    /// approved. The tool decides what the outcome means for its result.
    pub async fn request(
        &self,
        tool_name: &str,
        kind: crate::run::RequestKind,
        payload: Value,
        timeout: std::time::Duration,
    ) -> crate::run::RequestResolution {
        use crate::run::{PendingRequest, RequestId, RequestResolution, RequestTarget};
        let id = RequestId::from(format!(
            "{}/{}/{}",
            self.run_id,
            self.tool_call_id,
            uuid::Uuid::new_v4()
        ));
        let request = PendingRequest {
            id: id.clone(),
            run_id: self.run_id,
            kind: kind.clone(),
            payload,
            target: RequestTarget::ToolCall {
                tool_use_id: self.tool_call_id.clone(),
                tool_name: tool_name.to_string(),
            },
        };
        let rx = self.request_bus.open(request.clone()).await;
        self.emit_event(crate::events::RuntimeEvent::RequestOpened { request })
            .await;
        let resolution = tokio::select! {
            biased;
            () = self.cancel.cancelled() => {
                self.request_bus.close(&id).await;
                RequestResolution::Cancelled
            }
            waited = tokio::time::timeout(timeout, rx) => match waited {
                Ok(Ok(resolution)) => resolution,
                Ok(Err(_)) => RequestResolution::Cancelled,
                Err(_) => {
                    self.request_bus.close(&id).await;
                    RequestResolution::TimedOut
                }
            },
        };
        self.emit_event(crate::events::RuntimeEvent::RequestResolved {
            request_id: id,
            kind,
            resolution: resolution.clone(),
        })
        .await;
        resolution
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
}

#[cfg(test)]
mod tests;
