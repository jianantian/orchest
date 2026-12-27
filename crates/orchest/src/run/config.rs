//! Run configuration types: RunId, AgentConfig, RunState, RunStatus, SubAgentRuntime.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::budget::{BudgetConfig, BudgetUsage};
use crate::model::{ContentBlock, MediaSource, Message, ModelSpec, RequestOptions};
use crate::skill::executor::ScriptExecutor;
use crate::tool::mcp::McpServerConfig;
use crate::tool::{
    grant_key, DecisionBasis, Enforcement, EnforcementFacts, ExecutionBackend, PermissionAction,
    PermissionCall, PermissionDecision, PermissionPolicy, Tool,
};

use super::helpers::{min_option, min_option_f64};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SupervisionStrategy {
    #[default]
    Stop,
    Restart {
        max_retries: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RunId(pub uuid::Uuid);

impl RunId {
    pub fn new() -> Self {
        Self(uuid::Uuid::new_v4())
    }
}

impl Default for RunId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for RunId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// `RunInput::from_blocks` was given a content block that isn't valid as
/// run input.
#[derive(Debug, Clone, thiserror::Error)]
#[error("content block `{kind}` is not valid as run input (only Text/Image/Video/Audio are)")]
pub struct RunInputError {
    kind: &'static str,
}

/// The input for a single user turn passed to [`AgentRun::start`] — plain
/// text, or text combined with multimodal content such as images. Represents
/// exactly one user turn, not a full message history.
#[derive(Debug, Clone, PartialEq)]
pub struct RunInput {
    blocks: Vec<ContentBlock>,
}

impl RunInput {
    /// Plain text input (equivalent to the former `input: String` parameter).
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            blocks: vec![ContentBlock::Text(text.into())],
        }
    }

    /// Builds a `RunInput` from an explicit sequence of content blocks. Only
    /// `Text`, `Image`, `Video`, and `Audio` blocks are valid as user-turn
    /// input; `ToolUse`, `ToolResult`, `Thinking`, and `MidConvSystem` are
    /// runtime-internal or provider-specific semantics and are rejected.
    pub fn from_blocks(blocks: Vec<ContentBlock>) -> Result<Self, RunInputError> {
        for block in &blocks {
            let kind = match block {
                ContentBlock::Text(_)
                | ContentBlock::Image { .. }
                | ContentBlock::Video { .. }
                | ContentBlock::Audio { .. } => continue,
                ContentBlock::ToolUse { .. } => "tool_use",
                ContentBlock::ToolResult { .. } => "tool_result",
                ContentBlock::Thinking { .. } => "thinking",
                ContentBlock::MidConvSystem(_) => "mid_conv_system",
                _ => "unsupported",
            };
            return Err(RunInputError { kind });
        }
        Ok(Self { blocks })
    }

    /// Appends an image block (common path: a text question plus one image).
    pub fn with_image(mut self, source: MediaSource) -> Self {
        self.blocks.push(ContentBlock::Image {
            source,
            detail: None,
        });
        self
    }

    pub(crate) fn into_blocks(self) -> Vec<ContentBlock> {
        self.blocks
    }
}

impl From<String> for RunInput {
    fn from(text: String) -> Self {
        Self::text(text)
    }
}

impl From<&str> for RunInput {
    fn from(text: &str) -> Self {
        Self::text(text)
    }
}

/// Immutable configuration for a run: model, system prompt, budget, skills,
/// approval policy, hooks, handoffs, session, and supervision. Build it with
/// [`AgentConfig::builder`].
#[derive(Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AgentConfig {
    /// Explicit per-session context policy. Rebind on every start or resume.
    #[serde(skip)]
    pub context: Option<super::context::ContextConfig>,
    #[serde(skip)]
    pub durable_approval: Option<crate::session::approval::Options>,
    #[serde(skip)]
    pub(crate) input_gate: Arc<super::input::Gate>,
    #[serde(skip)]
    pub(crate) session_writer: Arc<std::sync::OnceLock<Arc<dyn Send + Sync>>>,
    /// Optional compare-and-resume condition. Never grants write permission.
    #[serde(skip)]
    pub resume_condition: Option<crate::session::inspection::Observation>,
    /// Host assertions for comparing policy and tool identity across starts.
    #[serde(skip)]
    pub execution_description: crate::session::inspection::ExecutionDescription,
    pub name: String,
    pub system_prompt: String,
    pub model: ModelConfig,
    pub budget: BudgetConfig,
    #[serde(default)]
    pub skills: SkillsConfig,
    #[serde(default)]
    pub runtime: RuntimeConfig,
    #[serde(skip)]
    pub hooks: Vec<std::sync::Arc<dyn crate::hook::Hook>>,
    #[serde(skip)]
    pub retry_policy: Option<super::retry::RetryPolicy>,
    #[serde(skip)]
    pub handoffs: Vec<crate::handoff::Handoff>,
    #[serde(skip)]
    pub session_store: Option<Arc<dyn crate::session::SessionStore>>,
    pub session_id: Option<String>,
    #[cfg(feature = "session-evidence")]
    #[serde(skip)]
    pub(crate) session_evidence: Option<crate::session::evidence::EvidenceSession>,
    /// When the session log is made durable. Recorded in the session's
    /// metadata.
    #[serde(default)]
    pub checkpoint_policy: crate::session::CheckpointPolicy,
    #[serde(default)]
    pub supervision_strategy: SupervisionStrategy,
}

impl std::fmt::Debug for AgentConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentConfig")
            .field("name", &self.name)
            .field("system_prompt", &self.system_prompt)
            .field("model", &self.model)
            .field("budget", &self.budget)
            .field("skills", &self.skills)
            .field("runtime", &self.runtime)
            .field("handoffs", &self.handoffs.len())
            .field("session_id", &self.session_id)
            .field("session_store", &self.session_store.is_some())
            .finish_non_exhaustive()
    }
}

impl AgentConfig {
    /// Opt in to local evidence for the configured SessionStore and session id.
    #[cfg(feature = "session-evidence")]
    pub fn with_session_evidence(
        mut self,
        capture: crate::session::evidence::EvidenceSession,
    ) -> Self {
        self.session_evidence = Some(capture);
        self
    }

    /// Returns a `SubAgentBuilder` to wrap this config as a callable tool.
    pub fn as_tool(
        &self,
        name: &str,
        description: &str,
    ) -> crate::tool::agent_as_tool::SubAgentBuilder {
        crate::tool::agent_as_tool::SubAgentBuilder::new(
            self.clone(),
            name.to_string(),
            description.to_string(),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelConfig {
    pub spec: ModelSpec,
    #[serde(default)]
    pub options: RequestOptions,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            spec: ModelSpec {
                provider: String::new(),
                model: String::new(),
                api_key_env: None,
                api_url: None,
                max_tokens: None,
                context_window_size: None,
            },
            options: RequestOptions::default(),
        }
    }
}

/// Skill registration for a run.
///
/// Registration is **fault-tolerant by default**: a skill that fails to
/// register (bundled tool script cannot be resolved, tool name already
/// taken, non-whitelisted executable) is skipped with a `SkillLoadWarning`
/// event carrying the path and reason, and the run starts without it.
/// Skipped skills never appear in the progressive-disclosure list. With
/// `strict: true` any such failure fails the run at startup instead.
///
/// Duplicate skill names are resolved deterministically: scanned manifests
/// are processed in ascending directory-path order, the first registration
/// wins, and later same-name skills are skipped with a warning.
///
/// Scanned skills are also checked against the Agent Skills spec
/// (name/description rules). Violations surface through the same
/// `SkillLoadWarning` channel but never block loading and never trip
/// `strict` mode — the skill keeps its declared frontmatter name.
///
/// SKILL.md files that fail to parse at all are likewise warn-only in every
/// mode: `strict` aborts startup on *registration* failures (duplicate names,
/// invalid bundled tools), not on scan-time problems.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SkillsConfig {
    pub dir: Option<String>,
    pub allowed: Option<Vec<String>>,
    #[serde(default)]
    pub disclosure: SkillDisclosure,
    /// Fail the run at startup when any skill fails to register, instead of
    /// skipping it with a warning. Defaults to `false` (fault-tolerant).
    #[serde(default)]
    pub strict: bool,
}

/// Progressive skill disclosure level for a run. `Progressive` (default)
/// injects scanned skill name/description metadata into the system prompt and
/// registers the built-in `load_skill` tool; `Off` disables both, keeping the
/// pre-disclosure behavior (bundled tools still register as before).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SkillDisclosure {
    #[default]
    Progressive,
    Off,
}

/// Tools added automatically by skill discovery. The host still controls
/// explicitly registered tools, and can further restrict the final tool list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SkillToolPolicy {
    /// Preserve the existing file reader and bundled executable tools.
    #[default]
    Full,
    /// Only register load_skill when disclosure is enabled. This allows
    /// reading resources in selected skill directories, not running scripts.
    LoadOnly,
}

impl std::str::FromStr for SkillToolPolicy {
    type Err = &'static str;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "full" => Ok(Self::Full),
            "load_only" => Ok(Self::LoadOnly),
            _ => Err("expected skill tool policy 'full' or 'load_only'"),
        }
    }
}

/// Custom approval predicate: given a tool's metadata, decide whether the call
/// requires approval. Takes priority over [`ApprovalMode`] when set.
pub type CustomApprovalFn = Arc<dyn Fn(&crate::tool::ToolMetadata) -> bool + Send + Sync>;

/// Run-level approval strategy. Works with the per-tool
/// [`Approval`](crate::tool::Approval) enum to decide whether a call needs approval.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ApprovalMode {
    /// Use each tool's `approval` field (default).
    #[default]
    PerTool,
    /// Never request approval.
    None,
    /// Request approval for every tool call.
    All,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ToolExecutionPolicy {
    #[default]
    Sequential,
    ParallelSafe,
}

// RuntimeConfig holds a non-Debug `Arc<dyn Fn>`, so Debug is implemented manually.
#[derive(Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RuntimeConfig {
    pub max_steps: u32,
    /// Require a locally validated JSON object at normal completion.
    /// This does not change tool authorization or the step budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_schema: Option<Value>,
    pub allowed_tools: Option<Vec<String>>,
    /// Controls only implicit tools registered by skill discovery.
    #[serde(default)]
    pub skill_tool_policy: SkillToolPolicy,
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
    #[serde(default)]
    pub tool_search_enabled: bool,
    #[serde(default)]
    pub compaction: Option<CompactionConfig>,
    #[serde(default)]
    pub webhook_enabled: bool,
    /// Whether Python/JavaScript code execution is enabled for this agent.
    ///
    /// **Security note**: Code execution requires an explicit
    /// [`ScriptExecutor`]. Use `BareSubprocessExecutor` only as an explicit
    /// development choice; production applications should inject a sandboxed or
    /// remote executor.
    #[serde(default)]
    pub code_execution_enabled: bool,
    /// Executor used by built-in code execution tools.
    ///
    /// Skipped during serialization because trait object process state and
    /// sandbox configuration must be rebuilt by the host application.
    #[serde(skip)]
    pub code_execution_executor: Option<Arc<dyn ScriptExecutor>>,
    #[serde(default)]
    pub run_depth: u32,
    #[serde(default)]
    pub approval_mode: ApprovalMode,
    #[serde(default)]
    pub tool_execution_policy: ToolExecutionPolicy,
    #[serde(default)]
    pub repeated_failure: RepeatedFailureConfig,
    /// Custom approval predicate. Takes priority over `approval_mode` when set.
    /// Not serialized (like hooks/retry_policy); only set via code.
    #[serde(skip)]
    pub custom_approval_fn: Option<CustomApprovalFn>,
    /// How long a blocking request (such as a tool approval) waits for the
    /// host. An unanswered request counts as not approved.
    #[serde(default = "default_request_timeout")]
    pub request_timeout: Duration,
    /// Host permission rules, evaluated by [`RuntimeConfig::decide`].
    #[serde(default)]
    pub permissions: PermissionPolicy,
    /// The isolated environment the host runs tools in, if any; only used to
    /// report [`RuntimeConfig::enforcement`]. Not serialized.
    #[serde(skip)]
    pub execution_backend: Option<Arc<dyn ExecutionBackend>>,
    /// Host overrides of tool interruptibility, by tool name: `true` lets a
    /// cancellation drop the call mid-flight, `false` lets it run to
    /// completion. Tools not listed use [`Tool::interruptible`].
    #[serde(default)]
    pub interruptible: std::collections::HashMap<String, bool>,
    /// Stops the run's external processes on cancellation. Not serialized.
    #[serde(skip)]
    pub process_terminator: Option<Arc<dyn super::process::ProcessTerminator>>,
    /// Capacity of the host's event channel. A full channel makes the run
    /// wait (backpressure); events are never dropped.
    #[serde(default = "default_event_channel_capacity")]
    pub event_channel_capacity: usize,
    /// Host storage that receives every event before the host does. Not
    /// serialized.
    #[serde(skip)]
    pub event_sink: Option<Arc<dyn super::delivery::DurableEventSink>>,
}

fn default_event_channel_capacity() -> usize {
    super::delivery::DEFAULT_EVENT_CHANNEL_CAPACITY
}

fn default_request_timeout() -> Duration {
    Duration::from_secs(3600)
}

impl RuntimeConfig {
    /// The single permission decision point for a tool call: allow, ask the
    /// host, or deny.
    ///
    /// The last matching host rule decides. With no matching rule,
    /// [`PermissionPolicy::unmatched`] decides when set; otherwise the custom
    /// approval predicate, then Draft/Commit defaults, then `approval_mode`
    /// and the tool's [`Approval`](crate::tool::Approval) — under which a tool
    /// with unknown effects asks. An `Ask` becomes `Allow` when `grants`
    /// holds a session-scoped approval of the same call
    /// ([`grant_key`](crate::tool::grant_key)); a `Deny` never does.
    pub fn decide(
        &self,
        call: &PermissionCall<'_>,
        metadata: &crate::tool::ToolMetadata,
        grants: &BTreeSet<String>,
    ) -> PermissionDecision {
        let rule = self.permissions.evaluate(call);
        let (action, basis) = match rule {
            Some((index, rule)) => (rule.action, DecisionBasis::Rule { index }),
            None => match self.permissions.unmatched {
                Some(action) => (action, DecisionBasis::Unmatched),
                None => self.declared_action(metadata),
            },
        };
        match action {
            PermissionAction::Allow => PermissionDecision::Allow { basis },
            PermissionAction::Deny => PermissionDecision::Deny {
                basis,
                reason: rule
                    .and_then(|(_, rule)| rule.reason.clone())
                    .unwrap_or_else(|| "denied by permission policy".into()),
            },
            _ if grants.contains(&grant_key(call.tool_name, call.input)) => {
                PermissionDecision::Allow {
                    basis: DecisionBasis::SessionGrant,
                }
            }
            _ => PermissionDecision::Ask { basis },
        }
    }

    fn declared_action(
        &self,
        meta: &crate::tool::ToolMetadata,
    ) -> (PermissionAction, DecisionBasis) {
        use crate::tool::{Approval, ToolExecutionMode};
        let ask = |yes: bool| {
            if yes {
                PermissionAction::Ask
            } else {
                PermissionAction::Allow
            }
        };
        if let Some(f) = &self.custom_approval_fn {
            return (ask(f(meta)), DecisionBasis::CustomPredicate);
        }
        match &meta.execution_mode {
            ToolExecutionMode::Draft { .. } => {
                return (PermissionAction::Allow, DecisionBasis::ToolDeclaration)
            }
            ToolExecutionMode::Commit { .. } => {
                return (PermissionAction::Ask, DecisionBasis::ToolDeclaration)
            }
            ToolExecutionMode::Normal => {}
        }
        match self.approval_mode {
            ApprovalMode::PerTool => {
                let asks = match meta.approval {
                    Approval::Never => false,
                    Approval::WhenRisky => meta.effects.has_side_effects(),
                    Approval::Always => true,
                };
                (ask(asks), DecisionBasis::ToolDeclaration)
            }
            ApprovalMode::None => (PermissionAction::Allow, DecisionBasis::ApprovalMode),
            ApprovalMode::All => (PermissionAction::Ask, DecisionBasis::ApprovalMode),
        }
    }

    /// Whether a cancellation may interrupt a call of `tool` mid-flight.
    pub fn is_interruptible(&self, tool: &dyn Tool) -> bool {
        self.interruptible
            .get(tool.name())
            .copied()
            .unwrap_or_else(|| tool.interruptible())
    }

    /// What this run's boundaries can be relied on for. See
    /// [`EnforcementFacts`].
    pub fn enforcement(&self) -> EnforcementFacts {
        let gate_open = self.permissions.is_empty()
            && self.custom_approval_fn.is_none()
            && self.approval_mode == ApprovalMode::None;
        let gate = if gate_open {
            Enforcement::None
        } else {
            Enforcement::Soft
        };
        let code_execution = self.code_execution_enabled.then(|| {
            self.code_execution_executor
                .as_ref()
                .map_or(Enforcement::None, |e| e.enforcement())
        });
        EnforcementFacts::new(self.execution_backend.as_deref(), gate, code_execution)
    }
}

impl std::fmt::Debug for RuntimeConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeConfig")
            .field("max_steps", &self.max_steps)
            .field("allowed_tools", &self.allowed_tools)
            .field("skill_tool_policy", &self.skill_tool_policy)
            .field("mcp_servers", &self.mcp_servers)
            .field("tool_search_enabled", &self.tool_search_enabled)
            .field("compaction", &self.compaction)
            .field("webhook_enabled", &self.webhook_enabled)
            .field("code_execution_enabled", &self.code_execution_enabled)
            .field(
                "code_execution_executor",
                &self.code_execution_executor.is_some(),
            )
            .field("run_depth", &self.run_depth)
            .field("approval_mode", &self.approval_mode)
            .field("tool_execution_policy", &self.tool_execution_policy)
            .field("repeated_failure", &self.repeated_failure)
            .field("custom_approval_fn", &self.custom_approval_fn.is_some())
            .field("request_timeout", &self.request_timeout)
            .field("permissions", &self.permissions)
            .field(
                "execution_backend",
                &self
                    .execution_backend
                    .as_ref()
                    .map(|b| b.name().to_string()),
            )
            .field("event_channel_capacity", &self.event_channel_capacity)
            .field("event_sink", &self.event_sink.is_some())
            .finish()
    }
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            max_steps: 100,
            result_schema: None,
            allowed_tools: None,
            skill_tool_policy: SkillToolPolicy::default(),
            mcp_servers: vec![],
            tool_search_enabled: false,
            compaction: None,
            webhook_enabled: false,
            code_execution_enabled: false,
            code_execution_executor: None,
            run_depth: 0,
            approval_mode: ApprovalMode::PerTool,
            tool_execution_policy: ToolExecutionPolicy::Sequential,
            repeated_failure: RepeatedFailureConfig::default(),
            custom_approval_fn: None,
            request_timeout: default_request_timeout(),
            permissions: PermissionPolicy::default(),
            execution_backend: None,
            interruptible: std::collections::HashMap::new(),
            process_terminator: None,
            event_channel_capacity: default_event_channel_capacity(),
            event_sink: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct RepeatedFailureConfig {
    pub threshold: usize,
}

impl Default for RepeatedFailureConfig {
    fn default() -> Self {
        Self { threshold: 3 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactionConfig {
    pub threshold: f32,
    pub recent_messages: usize,
}

impl Default for CompactionConfig {
    fn default() -> Self {
        Self {
            threshold: 0.8,
            recent_messages: 10,
        }
    }
}

// Builder

impl AgentConfig {
    pub fn builder(name: impl Into<String>, model: impl Into<String>) -> AgentConfigBuilder {
        AgentConfigBuilder::new(name, model)
    }

    /// A config for `model` with every other field at its default and no
    /// validation. Callers that assemble a config field by field (for example
    /// the language bindings) start here and assign the public fields;
    /// [`AgentConfig::builder`] is the validated path.
    pub fn new(name: impl Into<String>, model: ModelConfig) -> Self {
        Self {
            durable_approval: None,
            input_gate: Default::default(),
            session_writer: Default::default(),
            resume_condition: None,
            execution_description: Default::default(),
            context: None,
            name: name.into(),
            system_prompt: String::new(),
            model,
            budget: BudgetConfig::default(),
            skills: SkillsConfig::default(),
            runtime: RuntimeConfig::default(),
            hooks: vec![],
            retry_policy: None,
            handoffs: vec![],
            session_store: None,
            session_id: None,
            #[cfg(feature = "session-evidence")]
            session_evidence: None,
            checkpoint_policy: crate::session::CheckpointPolicy::default(),
            supervision_strategy: SupervisionStrategy::default(),
        }
    }

    pub fn with_hook(mut self, hook: std::sync::Arc<dyn crate::hook::Hook>) -> Self {
        self.hooks.push(hook);
        self
    }

    pub fn with_handoff(mut self, handoff: crate::handoff::Handoff) -> Self {
        self.handoffs.push(handoff);
        self
    }

    /// Register an input guardrail (reviews messages at `before_model`).
    pub fn with_input_guardrail(
        mut self,
        guardrail: std::sync::Arc<dyn crate::guardrail::InputGuardrail>,
    ) -> Self {
        self.hooks
            .push(std::sync::Arc::new(crate::guardrail::InputGuardrailHook(
                guardrail,
            )));
        self
    }

    /// Register an output guardrail (reviews the model response at `after_model`).
    pub fn with_output_guardrail(
        mut self,
        guardrail: std::sync::Arc<dyn crate::guardrail::OutputGuardrail>,
    ) -> Self {
        self.hooks
            .push(std::sync::Arc::new(crate::guardrail::OutputGuardrailHook(
                guardrail,
            )));
        self
    }

    /// Register a tool-input guardrail (reviews tool input at `before_tool`).
    pub fn with_tool_input_guardrail(
        mut self,
        guardrail: std::sync::Arc<dyn crate::guardrail::ToolInputGuardrail>,
    ) -> Self {
        self.hooks.push(std::sync::Arc::new(
            crate::guardrail::ToolInputGuardrailHook(guardrail),
        ));
        self
    }

    /// Register a tool-output guardrail (reviews tool output at `after_tool`).
    pub fn with_tool_output_guardrail(
        mut self,
        guardrail: std::sync::Arc<dyn crate::guardrail::ToolOutputGuardrail>,
    ) -> Self {
        self.hooks.push(std::sync::Arc::new(
            crate::guardrail::ToolOutputGuardrailHook(guardrail),
        ));
        self
    }

    pub fn with_loop_detection(self) -> Self {
        self.with_hook(std::sync::Arc::new(
            crate::hook::LoopDetectionHook::default(),
        ))
    }

    pub fn with_loop_detection_config(self, config: crate::hook::LoopDetectionConfig) -> Self {
        self.with_hook(std::sync::Arc::new(crate::hook::LoopDetectionHook::from(
            config,
        )))
    }

    /// Attach a session store (post-build chainable form; mirrors `AgentConfigBuilder::session_store`).
    ///
    /// The run records its session log under `session_id` in `store`.
    /// `session_store` is `#[serde(skip)]`, so a deserialized `AgentConfig`
    /// never carries a live store: `AgentRun::resume`/`resume_with_input`
    /// need it attached again and fail with `SessionError::NotConfigured`
    /// otherwise.
    pub fn with_session_store(
        mut self,
        store: Arc<dyn crate::session::SessionStore>,
        session_id: impl Into<String>,
    ) -> Self {
        self.session_store = Some(store);
        self.session_id = Some(session_id.into());
        self
    }
}

pub struct AgentConfigBuilder {
    name: String,
    system_prompt: String,
    model: ModelConfig,
    budget: BudgetConfig,
    skills: SkillsConfig,
    runtime: RuntimeConfig,
    hooks: Vec<std::sync::Arc<dyn crate::hook::Hook>>,
    retry_policy: Option<super::retry::RetryPolicy>,
    handoffs: Vec<crate::handoff::Handoff>,
    session_store: Option<Arc<dyn crate::session::SessionStore>>,
    session_id: Option<String>,
    checkpoint_policy: crate::session::CheckpointPolicy,
    supervision_strategy: SupervisionStrategy,
}

impl AgentConfigBuilder {
    pub fn new(name: impl Into<String>, model: impl Into<String>) -> Self {
        let model_str = model.into();
        Self {
            name: name.into(),
            system_prompt: String::new(),
            model: ModelConfig {
                spec: ModelSpec {
                    provider: String::new(),
                    model: model_str,
                    api_key_env: None,
                    api_url: None,
                    max_tokens: None,
                    context_window_size: None,
                },
                options: RequestOptions::default(),
            },
            budget: BudgetConfig {
                max_tokens: None,
                max_tool_calls: None,
                max_duration: None,
                max_cost_usd: None,
            },
            skills: SkillsConfig::default(),
            runtime: RuntimeConfig::default(),
            hooks: vec![],
            retry_policy: None,
            handoffs: vec![],
            session_store: None,
            session_id: None,
            checkpoint_policy: crate::session::CheckpointPolicy::default(),
            supervision_strategy: SupervisionStrategy::default(),
        }
    }

    pub fn supervision_strategy(mut self, strategy: SupervisionStrategy) -> Self {
        self.supervision_strategy = strategy;
        self
    }

    pub fn retry_policy(mut self, policy: super::retry::RetryPolicy) -> Self {
        self.retry_policy = Some(policy);
        self
    }

    pub fn system_prompt(mut self, prompt: impl Into<String>) -> Self {
        self.system_prompt = prompt.into();
        self
    }
    pub fn max_cost_usd(mut self, usd: f64) -> Self {
        self.budget.max_cost_usd = Some(usd);
        self
    }
    pub fn max_tokens(mut self, n: u64) -> Self {
        self.budget.max_tokens = Some(n);
        self
    }
    pub fn max_tool_calls(mut self, n: u32) -> Self {
        self.budget.max_tool_calls = Some(n);
        self
    }
    pub fn skills_dir(mut self, dir: impl Into<String>) -> Self {
        self.skills.dir = Some(dir.into());
        self
    }
    pub fn allowed_skills(mut self, skills: Vec<String>) -> Self {
        self.skills.allowed = Some(skills);
        self
    }
    /// Select which tools skill registration can add. Pair LoadOnly with
    /// allowed_skills to expose knowledge from a specific set of packages.
    pub fn skill_tool_policy(mut self, policy: SkillToolPolicy) -> Self {
        self.runtime.skill_tool_policy = policy;
        self
    }

    /// Set the progressive skill disclosure level. Defaults to
    /// [`SkillDisclosure::Progressive`]; pass [`SkillDisclosure::Off`] to
    /// disable system-prompt injection and the `load_skill` tool.
    pub fn skill_disclosure(mut self, disclosure: SkillDisclosure) -> Self {
        self.skills.disclosure = disclosure;
        self
    }
    /// Enable strict skill registration. Off by default: a skill that fails
    /// to register is skipped with a `SkillLoadWarning` and the run starts
    /// without it. When enabled, any skill registration failure fails the
    /// run at startup (`RunFailed`) — useful in CI or debugging.
    pub fn skills_strict(mut self, strict: bool) -> Self {
        self.skills.strict = strict;
        self
    }
    /// Request a JSON object and validate it locally before publishing success.
    /// Truncation, malformed JSON, duplicate keys and schema mismatches fail the run.
    /// Raw message events remain untrusted text. Configure tools separately.
    pub fn result_schema(mut self, schema: Value) -> Self {
        self.runtime.result_schema = Some(schema);
        self
    }

    pub fn max_steps(mut self, n: u32) -> Self {
        self.runtime.max_steps = n;
        self
    }
    pub fn mcp_server(mut self, config: McpServerConfig) -> Self {
        self.runtime.mcp_servers.push(config);
        self
    }
    pub fn enable_tool_search(mut self) -> Self {
        self.runtime.tool_search_enabled = true;
        self
    }
    pub fn enable_parallel_tools(mut self) -> Self {
        self.runtime.tool_execution_policy = ToolExecutionPolicy::ParallelSafe;
        self
    }
    /// Enable code execution registration.
    ///
    /// This does not select a default executor. A run with code execution
    /// enabled but no `ScriptExecutor` fails during startup. Prefer
    /// [`Self::code_execution_executor`] when enabling executable code paths.
    pub fn enable_code_execution(mut self) -> Self {
        self.runtime.code_execution_enabled = true;
        self
    }
    /// Enable code execution and inject the executor used by built-in Python
    /// and JavaScript execution tools.
    pub fn code_execution_executor(mut self, executor: Arc<dyn ScriptExecutor>) -> Self {
        self.runtime.code_execution_enabled = true;
        self.runtime.code_execution_executor = Some(executor);
        self
    }
    pub fn enable_compaction(mut self, config: CompactionConfig) -> Self {
        self.runtime.compaction = Some(config);
        self
    }
    pub fn run_depth(mut self, depth: u32) -> Self {
        self.runtime.run_depth = depth;
        self
    }
    pub fn approval_mode(mut self, mode: ApprovalMode) -> Self {
        self.runtime.approval_mode = mode;
        self
    }
    pub fn custom_approval<F>(mut self, f: F) -> Self
    where
        F: Fn(&crate::tool::ToolMetadata) -> bool + Send + Sync + 'static,
    {
        self.runtime.custom_approval_fn = Some(Arc::new(f));
        self
    }
    /// How long a blocking request waits before it counts as not approved
    /// (default one hour).
    pub fn request_timeout(mut self, timeout: Duration) -> Self {
        self.runtime.request_timeout = timeout;
        self
    }

    /// Host permission rules for the run's tool calls.
    pub fn permissions(mut self, policy: PermissionPolicy) -> Self {
        self.runtime.permissions = policy;
        self
    }

    /// Overrides whether a cancellation may interrupt calls of `tool`.
    pub fn interruptible(mut self, tool: impl Into<String>, interruptible: bool) -> Self {
        self.runtime
            .interruptible
            .insert(tool.into(), interruptible);
        self
    }

    /// Stops the run's external processes when the run is cancelled.
    pub fn process_terminator(
        mut self,
        terminator: Arc<dyn super::process::ProcessTerminator>,
    ) -> Self {
        self.runtime.process_terminator = Some(terminator);
        self
    }

    /// Sets the capacity of the host's event channel (at least 1).
    pub fn event_channel_capacity(mut self, capacity: usize) -> Self {
        self.runtime.event_channel_capacity = capacity.max(1);
        self
    }

    /// Writes every event to `sink` before delivering it to the host.
    pub fn event_sink(mut self, sink: Arc<dyn super::delivery::DurableEventSink>) -> Self {
        self.runtime.event_sink = Some(sink);
        self
    }

    /// Declares the isolated environment the run's tools execute in.
    pub fn execution_backend(mut self, backend: Arc<dyn ExecutionBackend>) -> Self {
        self.runtime.execution_backend = Some(backend);
        self
    }

    pub fn repeated_failure_threshold(mut self, threshold: usize) -> Self {
        self.runtime.repeated_failure.threshold = threshold;
        self
    }
    pub fn session_store(
        mut self,
        store: Arc<dyn crate::session::SessionStore>,
        session_id: impl Into<String>,
    ) -> Self {
        self.session_store = Some(store);
        self.session_id = Some(session_id.into());
        self
    }
    /// When the session log is made durable (default `EveryStep`).
    pub fn checkpoint_policy(mut self, policy: crate::session::CheckpointPolicy) -> Self {
        self.checkpoint_policy = policy;
        self
    }

    pub fn build(self) -> Result<AgentConfig, ConfigError> {
        if self.model.spec.model.is_empty() {
            return Err(ConfigError::MissingModel);
        }
        if self.runtime.max_steps == 0 {
            return Err(ConfigError::InvalidMaxSteps(0));
        }
        if let Some(cost) = self.budget.max_cost_usd {
            if cost < 0.0 {
                return Err(ConfigError::InvalidMaxCost(cost));
            }
        }
        if let Some(tokens) = self.budget.max_tokens {
            if tokens == 0 {
                return Err(ConfigError::InvalidMaxTokens(0));
            }
        }
        if let Some(calls) = self.budget.max_tool_calls {
            if calls == 0 {
                return Err(ConfigError::InvalidMaxToolCalls(0));
            }
        }
        if self.runtime.repeated_failure.threshold < 1 {
            return Err(ConfigError::InvalidRepeatedFailureThreshold(
                self.runtime.repeated_failure.threshold,
            ));
        }
        Ok(AgentConfig {
            durable_approval: None,
            input_gate: Default::default(),
            session_writer: Default::default(),
            resume_condition: None,
            execution_description: Default::default(),
            context: None,
            name: self.name,
            system_prompt: self.system_prompt,
            model: self.model,
            budget: self.budget,
            skills: self.skills,
            runtime: self.runtime,
            hooks: self.hooks,
            retry_policy: self.retry_policy,
            handoffs: self.handoffs,
            session_store: self.session_store,
            session_id: self.session_id,
            #[cfg(feature = "session-evidence")]
            session_evidence: None,
            checkpoint_policy: self.checkpoint_policy,
            supervision_strategy: self.supervision_strategy,
        })
    }
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError {
    #[error("model must be specified")]
    MissingModel,
    #[error("max_steps must be > 0, got {0}")]
    InvalidMaxSteps(u32),
    #[error("max_cost_usd must be non-negative, got {0}")]
    InvalidMaxCost(f64),
    #[error("max_tokens must be > 0, got {0}")]
    InvalidMaxTokens(u64),
    #[error("max_tool_calls must be > 0, got {0}")]
    InvalidMaxToolCalls(u32),
    #[error("repeated_failure.threshold must be > 0, got {0}")]
    InvalidRepeatedFailureThreshold(usize),
    #[error("SubAgentBuilder requires .model() before .build()")]
    SubAgentMissingModel,
    #[error("SubAgentBuilder requires .registry() before .build()")]
    SubAgentMissingRegistry,
    #[error(
        "SubAgentBuilder requires .input_schema(..) when .input_mapper(..) is set; \
         do not pair a custom mapper with the default {{\"input\": \"string\"}} schema"
    )]
    SubAgentMapperRequiresSchema,
    #[error("LlmWatcherBuilder requires .model() before .build()")]
    LlmWatcherMissingModel,
    #[error("watcher channel capacity must be > 0, got {0}")]
    InvalidWatcherCapacity(usize),
}

// Runtime types

#[derive(Serialize, Deserialize)]
pub struct RunState {
    pub run_id: RunId,
    pub schema_version: String,
    pub config: AgentConfig,
    pub messages: Vec<Message>,
    #[serde(skip)]
    pub available_tools: Vec<Arc<dyn Tool>>,
    pub step: u32,
    pub status: RunStatus,
    pub budget_used: BudgetUsage,
}

#[derive(Debug, Serialize, Deserialize)]
#[non_exhaustive]
pub enum RunStatus {
    Running,
    WaitingForApproval {
        tool_call: crate::tool::ToolCall,
    },
    WaitingForAsyncTool {
        tool_call: crate::tool::ToolCall,
        job_handle: crate::tool::async_job::JobHandle,
        #[serde(skip, default = "Instant::now")]
        since: Instant,
    },
    Completed {
        output: Value,
    },
    Failed {
        error: String,
    },
    Aborted,
}

pub struct AgentRun;

pub struct SubAgentRuntime;

impl SubAgentRuntime {
    pub fn cap_budget(requested: &BudgetConfig, parent_remaining: &BudgetConfig) -> BudgetConfig {
        BudgetConfig {
            max_tokens: min_option(requested.max_tokens, parent_remaining.max_tokens),
            max_tool_calls: min_option(requested.max_tool_calls, parent_remaining.max_tool_calls),
            max_duration: min_option(requested.max_duration, parent_remaining.max_duration),
            max_cost_usd: min_option_f64(requested.max_cost_usd, parent_remaining.max_cost_usd),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_requires_and_exposes_agent_name() {
        let config = AgentConfig::builder("researcher", "test-model")
            .system_prompt("research carefully")
            .build()
            .unwrap();

        assert_eq!(config.name, "researcher");
    }

    #[test]
    fn builder_sets_fields_correctly() {
        let config = AgentConfig::builder("test-agent", "anthropic/claude-sonnet-4-6")
            .system_prompt("test")
            .max_cost_usd(1.0)
            .skills_dir("./skills")
            .max_steps(50)
            .enable_tool_search()
            .enable_parallel_tools()
            .build()
            .unwrap();
        assert_eq!(config.system_prompt, "test");
        assert_eq!(config.budget.max_cost_usd, Some(1.0));
        assert_eq!(config.skills.dir.as_deref(), Some("./skills"));
        assert_eq!(config.runtime.max_steps, 50);
        assert!(config.runtime.tool_search_enabled);
        assert_eq!(
            config.runtime.tool_execution_policy,
            ToolExecutionPolicy::ParallelSafe
        );
    }

    #[test]
    fn builder_skills_strict_defaults_off_and_toggles() {
        let config = AgentConfig::builder("test-agent", "m").build().unwrap();
        assert!(!config.skills.strict);
        let config = AgentConfig::builder("test-agent", "m")
            .skills_strict(true)
            .build()
            .unwrap();
        assert!(config.skills.strict);
    }

    #[test]
    fn serde_round_trip() {
        let config = AgentConfig::builder("test-agent", "test-model")
            .system_prompt("round trip")
            .max_steps(5)
            .enable_compaction(CompactionConfig::default())
            .build()
            .unwrap();
        let json = serde_json::to_string(&config).expect("serialize");
        let deserialized: AgentConfig = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(deserialized.name, "test-agent");
        assert_eq!(deserialized.system_prompt, "round trip");
        assert_eq!(deserialized.runtime.max_steps, 5);
        assert!(deserialized.runtime.compaction.is_some());
    }

    #[test]
    fn missing_model_rejected() {
        let err = AgentConfig::builder("test-agent", "").build().unwrap_err();
        assert!(matches!(err, ConfigError::MissingModel));
    }

    #[test]
    fn run_input_text_produces_single_text_block() {
        let input = RunInput::text("hello");
        assert_eq!(input.blocks, vec![ContentBlock::Text("hello".to_string())]);
    }

    #[test]
    fn run_input_from_string_and_str() {
        let a: RunInput = "hi".into();
        let b: RunInput = String::from("hi").into();
        assert_eq!(a, RunInput::text("hi"));
        assert_eq!(b, RunInput::text("hi"));
    }

    #[test]
    fn run_input_with_image_appends_block() {
        let input = RunInput::text("describe this").with_image(MediaSource::Url {
            url: "https://example.com/cat.png".to_string(),
        });
        assert_eq!(input.blocks.len(), 2);
        assert!(matches!(input.blocks[1], ContentBlock::Image { .. }));
    }

    #[test]
    fn run_input_from_blocks_accepts_text_image_video_audio() {
        let blocks = vec![
            ContentBlock::Text("hi".to_string()),
            ContentBlock::Image {
                source: MediaSource::Url {
                    url: "https://example.com/a.png".to_string(),
                },
                detail: None,
            },
            ContentBlock::Video {
                source: MediaSource::Url {
                    url: "https://example.com/a.mp4".to_string(),
                },
                fps: None,
                detail: None,
                max_long_side_pixel: None,
            },
            ContentBlock::Audio {
                source: MediaSource::Url {
                    url: "https://example.com/a.mp3".to_string(),
                },
            },
        ];
        assert!(RunInput::from_blocks(blocks).is_ok());
    }

    #[test]
    fn run_input_from_blocks_empty_is_ok() {
        assert!(RunInput::from_blocks(vec![]).is_ok());
    }

    #[test]
    fn run_input_from_blocks_rejects_tool_use() {
        let err = RunInput::from_blocks(vec![ContentBlock::ToolUse {
            id: "1".to_string(),
            name: "x".to_string(),
            input: serde_json::json!({}),
        }])
        .unwrap_err();
        assert_eq!(err.kind, "tool_use");
    }

    #[test]
    fn run_input_from_blocks_rejects_tool_result() {
        let err = RunInput::from_blocks(vec![ContentBlock::ToolResult {
            tool_use_id: "1".to_string(),
            content: serde_json::json!({}),
        }])
        .unwrap_err();
        assert_eq!(err.kind, "tool_result");
    }

    #[test]
    fn run_input_from_blocks_rejects_thinking() {
        let err = RunInput::from_blocks(vec![ContentBlock::Thinking {
            text: None,
            signature: None,
            provider_details: None,
        }])
        .unwrap_err();
        assert_eq!(err.kind, "thinking");
    }

    #[test]
    fn run_input_from_blocks_rejects_mid_conv_system() {
        let err =
            RunInput::from_blocks(vec![ContentBlock::MidConvSystem("hi".to_string())]).unwrap_err();
        assert_eq!(err.kind, "mid_conv_system");
    }

    #[test]
    fn zero_max_steps_rejected() {
        let err = AgentConfig::builder("test-agent", "m")
            .max_steps(0)
            .build()
            .unwrap_err();
        assert!(matches!(err, ConfigError::InvalidMaxSteps(0)));
    }

    #[test]
    fn negative_max_cost_rejected() {
        let err = AgentConfig::builder("test-agent", "m")
            .max_cost_usd(-1.0)
            .build()
            .unwrap_err();
        assert!(matches!(err, ConfigError::InvalidMaxCost(c) if c < 0.0));
    }

    #[test]
    fn zero_max_tokens_rejected() {
        let _no_max = AgentConfig::builder("test-agent", "m").build().unwrap(); // default has no max_tokens
                                                                                // Now test with explicit 0
        let mut builder = AgentConfig::builder("test-agent", "m");
        builder.budget.max_tokens = Some(0);
        let err = builder.build().unwrap_err();
        assert!(matches!(err, ConfigError::InvalidMaxTokens(0)));
    }

    #[test]
    fn zero_max_tool_calls_rejected() {
        let mut builder = AgentConfig::builder("test-agent", "m");
        builder.budget.max_tool_calls = Some(0);
        let err = builder.build().unwrap_err();
        assert!(matches!(err, ConfigError::InvalidMaxToolCalls(0)));
    }

    #[test]
    fn zero_repeated_failure_threshold_rejected() {
        let err = AgentConfig::builder("test-agent", "m")
            .repeated_failure_threshold(0)
            .build()
            .unwrap_err();
        assert!(matches!(
            err,
            ConfigError::InvalidRepeatedFailureThreshold(0)
        ));
    }

    #[test]
    fn valid_config_succeeds() {
        let config = AgentConfig::builder("test-agent", "anthropic/claude-sonnet-4-6")
            .system_prompt("test")
            .max_cost_usd(1.0)
            .max_steps(10)
            .build()
            .unwrap();
        assert_eq!(config.runtime.repeated_failure.threshold, 3);
    }
}
