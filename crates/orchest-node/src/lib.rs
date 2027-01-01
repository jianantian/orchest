//! Node.js (napi-rs) bindings for the Orchest agent runtime.
//!
//! This crate only does type conversion and FFI glue between JavaScript and
//! `orchest`; all business logic lives in core. The public surface
//! is the `Agent` class exposed to Node via napi.

// napi-derive compiles the export registration that references `#[napi]`
// items only outside `cfg(test)`, so in the test build the exports in the
// private modules (`asr`, `atomic`, `decision`, …) look unused. Normal builds
// still lint dead code.
#![cfg_attr(test, allow(dead_code))] // justified: napi export registration is not compiled under cfg(test)

mod asr;
mod asr_stream;
mod atomic;
mod decision;
mod error;
mod evidence;
mod gen;
mod run_stream;
mod tts;

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use napi::threadsafe_function::{
    ErrorStrategy, ThreadSafeCallContext, ThreadsafeFunction, ThreadsafeFunctionCallMode,
};
use napi::Env;
use napi_derive::napi;
use orchest::bindings::run::{BindingAgent, BindingRunSlot};
use orchest::bindings::tools::{agent_tool, write_file_tool};
use run_stream::{run_error, NativeRun, SessionOptions};
use serde_json::Value;

use orchest::bindings::{
    budget_config_from_binding, messages_from_wire_values, parse_binding_approval,
    parse_binding_approval_mode, runtime_event_to_wire_value, BindingBudgetConfig,
    BindingNameStyle,
};
use orchest::model::{
    CachePolicy, CompatibilityPolicy, ModelSpec, ProviderRuntimeConfig,
    RequestOptions as RustRequestOptions, ThinkingLevel,
};
use orchest::run::{
    AgentConfig, AgentRun, ModelConfig, RetryPolicy, RunInput, SkillDisclosure, SkillToolPolicy,
    SkillsConfig,
};
use orchest::tool::async_job::{JobHandle, JobStatus, PollFn};
use orchest::tool::registry::ToolRegistry;
use orchest::tool::{
    Approval, JsonSchema, Tool, ToolContext, ToolError, ToolExecutionMode, ToolMetadata,
    ToolOutput, ToolSource,
};
use orchest_provider::{create_adapter_from_config, normalize_provider_model};

fn parse_execution_mode_node(
    mode: Option<&str>,
    commit_tool: Option<String>,
    draft_tool: Option<String>,
) -> napi::Result<ToolExecutionMode> {
    match mode {
        None | Some("normal") => Ok(ToolExecutionMode::Normal),
        Some("draft") => {
            let commit_tool = commit_tool.ok_or_else(|| {
                napi::Error::from_reason("executionMode 'draft' requires commitTool")
            })?;
            Ok(ToolExecutionMode::Draft { commit_tool })
        }
        Some("commit") => {
            let draft_tool = draft_tool.ok_or_else(|| {
                napi::Error::from_reason("executionMode 'commit' requires draftTool")
            })?;
            Ok(ToolExecutionMode::Commit { draft_tool })
        }
        Some(other) => Err(napi::Error::from_reason(format!(
            "invalid executionMode '{other}'; expected normal|draft|commit"
        ))),
    }
}

fn execution_mode_from_options(
    options: Option<&serde_json::Value>,
) -> napi::Result<ToolExecutionMode> {
    let mode = options
        .and_then(|o| o.get("executionMode").or_else(|| o.get("execution_mode")))
        .and_then(|v| v.as_str());
    let commit_tool = options
        .and_then(|o| o.get("commitTool").or_else(|| o.get("commit_tool")))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let draft_tool = options
        .and_then(|o| o.get("draftTool").or_else(|| o.get("draft_tool")))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    parse_execution_mode_node(mode, commit_tool, draft_tool)
}

fn shared_runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Runtime::new().expect("failed to create tokio runtime"))
}

#[napi(object)]
pub struct AgentOptions {
    pub name: String,
    pub model: String,
    pub system_prompt: String,
    pub skills_dir: Option<String>,
    pub skill_disclosure: Option<bool>,
    pub allowed_skills: Option<Vec<String>>,
    pub skill_tool_policy: Option<String>,
    pub result_schema: Option<Value>,
    pub api_key: Option<String>,
    pub api_key_env: Option<String>,
    pub api_url: Option<String>,
    pub max_tokens: Option<u32>,
    pub request_options: Option<RequestOptions>,
    pub budget: Option<BudgetOptions>,
    /// Run-level approval policy: "perTool" | "none" | "all".
    pub approval_mode: Option<String>,
    /// Set to `true` to enable the recommended model retry policy
    /// (429 / 5xx / timeout / stream-interrupt, 3 retries, exponential
    /// backoff 1s→30s with jitter). Default: no retries.
    pub retry: Option<bool>,
}

#[napi(object)]
pub struct RequestOptions {
    pub thinking: Option<String>,
    pub thinking_budget_tokens: Option<u32>,
    pub include_thinking: Option<bool>,
    pub compatibility_policy: Option<String>,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub cache_policy: Option<String>,
}

#[napi(object)]
pub struct BudgetOptions {
    pub max_tokens: Option<i64>,
    pub max_tool_calls: Option<i32>,
    pub max_duration_secs: Option<i64>,
    pub max_cost_usd: Option<f64>,
}

#[napi(object)]
pub struct ToolRegistration {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
    pub side_effect: Option<bool>,
    /// Declared effects ("read", "write_workspace", "write_outside",
    /// "network", "credential", "destructive", "process"); overrides
    /// `sideEffect` when given.
    pub effects: Option<Vec<String>>,
    /// Approval level: "never" | "whenRisky" | "always".
    pub approval: Option<String>,
    /// Execution mode: "normal" | "draft" | "commit".
    pub execution_mode: Option<String>,
    pub commit_tool: Option<String>,
    pub draft_tool: Option<String>,
}

/// Tool backed by a JavaScript handler function.
/// The handler is called via a ThreadsafeFunction and returns its result
/// through the callback mechanism.
struct JsTool {
    name: String,
    description: String,
    input_schema: JsonSchema,
    metadata: ToolMetadata,
    handler: ThreadsafeFunction<Value, ErrorStrategy::Fatal>,
}

const _: () = {
    fn assert_send<T: Send>() {}
    fn assert_sync<T: Sync>() {}

    fn check_threadsafe_function_bounds() {
        assert_send::<ThreadsafeFunction<Value, ErrorStrategy::Fatal>>();
        assert_sync::<ThreadsafeFunction<Value, ErrorStrategy::Fatal>>();
    }

    let _ = check_threadsafe_function_bounds;
};

// Safety: JsTool contains a napi ThreadsafeFunction. The const assertion above
// verifies the concrete ThreadsafeFunction type is Send + Sync for the pinned
// napi-rs version, so forwarding those auto-traits to JsTool is sound.
unsafe impl Send for JsTool {}
unsafe impl Sync for JsTool {}

#[async_trait]
impl Tool for JsTool {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn input_schema(&self) -> &JsonSchema {
        &self.input_schema
    }

    fn output_schema(&self) -> Option<&JsonSchema> {
        None
    }

    fn metadata(&self) -> &ToolMetadata {
        &self.metadata
    }

    async fn execute(&self, input: Value, _ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let (tx, rx) = tokio::sync::oneshot::channel::<Result<Value, String>>();
        let tx = std::sync::Mutex::new(Some(tx));

        self.handler.call_with_return_value(
            input,
            ThreadsafeFunctionCallMode::NonBlocking,
            move |result: Value| {
                if let Some(sender) = tx.lock().unwrap().take() {
                    let _ = sender.send(Ok(result));
                }
                Ok(())
            },
        );

        let result = rx.await.map_err(|_| {
            ToolError::fatal("JS handler did not return a value").with_code("JS_HANDLER_ERROR")
        })?;

        let value = result.map_err(|e| ToolError::fatal(e).with_code("JS_HANDLER_ERROR"))?;

        // Check for async job return shape
        if let Some(async_job) = value.get("async_job") {
            if let Some(job_id) = async_job.get("job_id").and_then(|v| v.as_str()) {
                let poll_interval_ms = async_job
                    .get("poll_interval_ms")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1000);
                return Ok(ToolOutput::AsyncJob(JobHandle {
                    job_id: job_id.to_string(),
                    poll: None,
                    poll_interval: Duration::from_millis(poll_interval_ms),
                    timeout: None,
                    webhook: None,
                }));
            }
        }

        Ok(ToolOutput::Immediate(value))
    }
}

/// Async tool backed by a JS initial-handler + a JS poll-handler.
///
/// The initial handler receives the tool input and returns `{ job_id, poll_interval_ms? }`.
/// The poll handler receives `job_id: string` and returns
/// `{ status: "pending"|"completed"|"failed", progress?, message?, result?, error? }`.
struct JsAsyncTool {
    name: String,
    description: String,
    input_schema: JsonSchema,
    metadata: ToolMetadata,
    handler: ThreadsafeFunction<Value, ErrorStrategy::Fatal>,
    poll_handler: ThreadsafeFunction<Value, ErrorStrategy::Fatal>,
}

unsafe impl Send for JsAsyncTool {}
unsafe impl Sync for JsAsyncTool {}

#[async_trait]
impl Tool for JsAsyncTool {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn input_schema(&self) -> &JsonSchema {
        &self.input_schema
    }

    fn output_schema(&self) -> Option<&JsonSchema> {
        None
    }

    fn metadata(&self) -> &ToolMetadata {
        &self.metadata
    }

    async fn execute(&self, input: Value, _ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        // Phase 1: call the initial handler to get { job_id, poll_interval_ms? }
        let (tx, rx) = tokio::sync::oneshot::channel::<Result<Value, String>>();
        let tx = std::sync::Mutex::new(Some(tx));

        self.handler.call_with_return_value(
            input,
            ThreadsafeFunctionCallMode::NonBlocking,
            move |result: Value| {
                if let Some(sender) = tx.lock().unwrap().take() {
                    let _ = sender.send(Ok(result));
                }
                Ok(())
            },
        );

        let result = rx
            .await
            .map_err(|_| {
                ToolError::fatal("JS async handler channel closed").with_code("CHANNEL_CLOSED")
            })?
            .map_err(|e| ToolError::fatal(e).with_code("JS_HANDLER_ERROR"))?;

        let job_id = result
            .get("job_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                ToolError::fatal("async tool handler must return { job_id: string }")
                    .with_code("MISSING_JOB_ID")
            })?
            .to_string();

        let poll_interval_ms = result
            .get("poll_interval_ms")
            .and_then(|v| v.as_u64())
            .unwrap_or(1000);

        // Phase 2: wrap the poll handler in a PollFn, passing job_id on each call
        let poll_handler = self.poll_handler.clone();
        let job_id_for_poll = job_id.clone();

        let poll_fn: Arc<PollFn> = Arc::new(move || {
            let ph = poll_handler.clone();
            let jid = job_id_for_poll.clone();
            Box::pin(async move {
                let (tx2, rx2) = tokio::sync::oneshot::channel::<Result<Value, String>>();
                let tx2 = std::sync::Mutex::new(Some(tx2));

                ph.call_with_return_value(
                    Value::String(jid),
                    ThreadsafeFunctionCallMode::NonBlocking,
                    move |result: Value| {
                        if let Some(sender) = tx2.lock().unwrap().take() {
                            let _ = sender.send(Ok(result));
                        }
                        Ok(())
                    },
                );

                let result = rx2
                    .await
                    .map_err(|_| {
                        ToolError::fatal("JS poll handler channel closed")
                            .with_code("CHANNEL_CLOSED")
                    })?
                    .map_err(|e| ToolError::fatal(e).with_code("POLL_HANDLER_ERROR"))?;

                match result.get("status").and_then(|v| v.as_str()) {
                    Some("completed") => Ok(JobStatus::Completed(
                        result.get("result").cloned().unwrap_or(Value::Null),
                    )),
                    Some("failed") => Ok(JobStatus::Failed(
                        result
                            .get("error")
                            .and_then(|v| v.as_str())
                            .unwrap_or("async job failed")
                            .to_string(),
                    )),
                    _ => Ok(JobStatus::Pending {
                        progress: result
                            .get("progress")
                            .and_then(|v| v.as_f64())
                            .map(|v| v as f32),
                        message: result
                            .get("message")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string()),
                    }),
                }
            })
        });

        Ok(ToolOutput::AsyncJob(JobHandle {
            job_id,
            poll: Some(poll_fn),
            poll_interval: Duration::from_millis(poll_interval_ms),
            timeout: None,
            webhook: None,
        }))
    }
}

/// Tool with no handler (schema-only, for backwards compatibility).
struct StaticTool {
    name: String,
    description: String,
    input_schema: JsonSchema,
    metadata: ToolMetadata,
}

#[async_trait]
impl Tool for StaticTool {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn input_schema(&self) -> &JsonSchema {
        &self.input_schema
    }

    fn output_schema(&self) -> Option<&JsonSchema> {
        None
    }

    fn metadata(&self) -> &ToolMetadata {
        &self.metadata
    }

    async fn execute(
        &self,
        _input: Value,
        _ctx: &ToolContext,
    ) -> std::result::Result<ToolOutput, ToolError> {
        Err(ToolError::fatal(format!(
            "tool '{}' has no handler — register with registerToolWithHandler",
            self.name
        ))
        .with_code("NO_HANDLER"))
    }
}

#[napi]
pub struct Agent {
    name: String,
    model: String,
    system_prompt: String,
    api_key: Option<String>,
    api_key_env: Option<String>,
    api_url: Option<String>,
    max_tokens: Option<u32>,
    request_options: RustRequestOptions,
    skills_dir: Option<String>,
    skill_disclosure: Option<bool>,
    allowed_skills: Option<Vec<String>>,
    skill_tool_policy: SkillToolPolicy,
    result_schema: Option<Value>,
    budget: Option<BudgetOptions>,
    approval_mode: Option<String>,
    retry: Option<bool>,
    tools: Mutex<Vec<Arc<dyn Tool>>>,
    run_slot: BindingRunSlot,
}

#[napi]
impl Agent {
    #[napi(constructor)]
    pub fn new(options: AgentOptions) -> napi::Result<Self> {
        Ok(Self {
            name: options.name,
            model: options.model,
            system_prompt: options.system_prompt,
            api_key: options.api_key,
            api_key_env: options.api_key_env,
            api_url: options.api_url,
            max_tokens: options.max_tokens,
            request_options: options
                .request_options
                .map(rust_request_options_from_js)
                .transpose()
                .map_err(napi::Error::from_reason)?
                .unwrap_or_default(),
            skills_dir: options.skills_dir,
            skill_disclosure: options.skill_disclosure,
            allowed_skills: options.allowed_skills,
            result_schema: options.result_schema,
            skill_tool_policy: options
                .skill_tool_policy
                .as_deref()
                .map(str::parse)
                .transpose()
                .map_err(napi::Error::from_reason)?
                .unwrap_or_default(),
            budget: options.budget,
            approval_mode: options.approval_mode,
            retry: options.retry,
            tools: Mutex::new(Vec::new()),
            run_slot: BindingRunSlot::default(),
        })
    }

    /// Register a tool with schema only (no handler — tool calls will error).
    /// For tools with handlers, use `registerToolWithHandler`.
    #[napi]
    pub fn register_tool(&self, options: ToolRegistration) -> napi::Result<()> {
        let resolved = parse_binding_approval(options.approval.as_deref(), Approval::Never);
        let execution_mode = parse_execution_mode_node(
            options.execution_mode.as_deref(),
            options.commit_tool,
            options.draft_tool,
        )?;
        let effects = orchest::bindings::parse_binding_effects(
            options.effects.as_deref(),
            options.side_effect.unwrap_or(false),
        )
        .map_err(napi::Error::from_reason)?;
        let tool = StaticTool {
            name: options.name.clone(),
            description: options.description.clone(),
            input_schema: options.input_schema,
            metadata: ToolMetadata {
                effects,
                approval: resolved,
                execution_mode,
                source: ToolSource::InProcess,
                ..ToolMetadata::default()
            },
        };

        self.push_tool(Arc::new(tool))?;
        Ok(())
    }

    /// Register a tool with an executable JavaScript handler function.
    /// The handler receives the parsed input object and should return a
    /// JSON-serializable value. Errors thrown become ToolCallFailed events.
    #[napi(
        ts_args_type = "name: string, description: string, inputSchema: Record<string, unknown>, handler: (input: any) => any, options?: { sideEffect?: boolean, effects?: string[], approval?: string, executionMode?: 'normal' | 'draft' | 'commit', commitTool?: string, draftTool?: string }"
    )]
    #[allow(clippy::too_many_arguments)] // justified: NAPI binding mirrors JS API surface
    pub fn register_tool_with_handler(
        &self,
        env: Env,
        name: String,
        description: String,
        input_schema: serde_json::Value,
        handler: napi::JsFunction,
        options: Option<serde_json::Value>,
    ) -> napi::Result<()> {
        let approval_str = options
            .as_ref()
            .and_then(|o| o.get("approval"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let effects = effects_from_options(options.as_ref())?;
        let resolved = parse_binding_approval(approval_str.as_deref(), Approval::Never);
        let execution_mode = execution_mode_from_options(options.as_ref())?;

        let tsfn = tool_callback(&env, handler)?;

        let tool = JsTool {
            name: name.clone(),
            description,
            input_schema,
            metadata: ToolMetadata {
                effects,
                approval: resolved,
                execution_mode,
                source: ToolSource::InProcess,
                ..ToolMetadata::default()
            },
            handler: tsfn,
        };

        self.push_tool(Arc::new(tool))?;
        Ok(())
    }

    /// Register an async tool with a separate poll handler.
    ///
    /// `handler(input)` should return `{ job_id: string, poll_interval_ms?: number }`.
    /// `pollHandler(jobId)` is called on each poll interval and should return
    /// `{ status: "pending"|"completed"|"failed", progress?: number, message?: string, result?: any, error?: string }`.
    #[napi(
        ts_args_type = "name: string, description: string, inputSchema: Record<string, unknown>, handler: (input: any) => { job_id: string; poll_interval_ms?: number }, pollHandler: (jobId: string) => { status: string; progress?: number; message?: string; result?: any; error?: string }, options?: { sideEffect?: boolean; effects?: string[]; approval?: string, executionMode?: 'normal' | 'draft' | 'commit', commitTool?: string, draftTool?: string }"
    )]
    #[allow(clippy::too_many_arguments)] // justified: napi-rs exposes the JavaScript registration API as positional arguments.
    pub fn register_async_tool_with_handler(
        &self,
        env: Env,
        name: String,
        description: String,
        input_schema: serde_json::Value,
        handler: napi::JsFunction,
        poll_handler: napi::JsFunction,
        options: Option<serde_json::Value>,
    ) -> napi::Result<()> {
        let approval_str = options
            .as_ref()
            .and_then(|o| o.get("approval"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let effects = effects_from_options(options.as_ref())?;
        let resolved = parse_binding_approval(approval_str.as_deref(), Approval::Never);
        let execution_mode = execution_mode_from_options(options.as_ref())?;

        let handler_tsfn = tool_callback(&env, handler)?;
        let poll_tsfn = tool_callback(&env, poll_handler)?;

        let tool = JsAsyncTool {
            name,
            description,
            input_schema,
            metadata: ToolMetadata {
                effects,
                approval: resolved,
                execution_mode,
                source: ToolSource::InProcess,
                ..ToolMetadata::default()
            },
            handler: handler_tsfn,
            poll_handler: poll_tsfn,
        };

        self.push_tool(Arc::new(tool))?;
        Ok(())
    }

    /// Register a configured Agent as a tool.
    #[napi]
    pub fn register_agent_tool(
        &self,
        name: String,
        description: String,
        agent: &Agent,
        input_key: Option<String>,
    ) -> napi::Result<()> {
        let agent = agent.prepare_agent()?;
        let tool = agent_tool(&name, &description, agent, input_key).map_err(|error| {
            napi::Error::from_reason(format!("failed to build sub-agent tool: {error}"))
        })?;
        self.push_tool(tool)
    }

    /// Register the shared built-in write_file tool. Approval defaults to always.
    #[napi]
    pub fn register_write_file_tool(&self, approval: Option<String>) -> napi::Result<()> {
        self.push_tool(write_file_tool(approval.as_deref()))
    }

    #[napi(js_name = "_startRun")]
    pub async fn start_run(
        &self,
        input: String,
        messages: Option<Vec<Value>>,
        session: Option<SessionOptions>,
        evidence: Option<evidence::NativeEvidenceStore>,
    ) -> napi::Result<NativeRun> {
        let reservation = self.run_slot.reserve().map_err(run_error)?;
        let session = session
            .map(SessionOptions::into_binding)
            .transpose()
            .map_err(run_error)?
            .map(|options| options.with_evidence(evidence.map(|store| store.0)));
        let agent = self.prepare_agent()?;
        let initial_messages = parse_messages(messages)?;
        let stream = reservation
            .start(agent, RunInput::text(input), initial_messages, session)
            .await
            .map_err(run_error)?;
        Ok(NativeRun {
            stream: Arc::new(stream),
        })
    }

    #[napi(js_name = "_resumeSession")]
    pub async fn resume_session(
        &self,
        session: Option<SessionOptions>,
        input: Option<String>,
        evidence: Option<evidence::NativeEvidenceStore>,
    ) -> napi::Result<NativeRun> {
        let reservation = self.run_slot.reserve().map_err(run_error)?;
        let session = session
            .ok_or_else(|| run_error(orchest::session::SessionError::NotConfigured.into()))?;
        let session = session
            .into_binding()
            .map_err(run_error)?
            .with_evidence(evidence.map(|store| store.0));
        let agent = self.prepare_agent()?;
        let stream = reservation
            .resume(agent, session, input.map(RunInput::text))
            .await
            .map_err(run_error)?;
        Ok(NativeRun {
            stream: Arc::new(stream),
        })
    }

    #[napi]
    pub async fn run_sync(
        &self,
        input: String,
        messages: Option<Vec<Value>>,
    ) -> napi::Result<Vec<Value>> {
        let reservation = self.run_slot.reserve().map_err(run_error)?;
        let BindingAgent {
            config,
            model,
            registry,
        } = self.prepare_agent()?;
        let initial_messages = parse_messages(messages)?;
        let (handle, mut events) = AgentRun::start_with_messages(
            config,
            initial_messages,
            RunInput::text(input),
            model,
            registry,
        );
        let run = reservation.attach(handle);

        let mut result = Vec::new();
        while let Some(event) = events.recv().await {
            result.push(event);
        }
        run.join().await;
        result
            .iter()
            .map(|event| {
                runtime_event_to_wire_value(event)
                    .map_err(|error| napi::Error::from_reason(format!("serialize error: {error}")))
            })
            .collect()
    }

    #[napi(
        ts_args_type = "input: string, onEvent: (event: Record<string, unknown>) => void, messages?: Array<Record<string, unknown>>"
    )]
    pub fn run_stream(
        &self,
        input: String,
        on_event: napi::JsFunction,
        messages: Option<Vec<Value>>,
    ) -> napi::Result<()> {
        let reservation = self.run_slot.reserve().map_err(run_error)?;
        let BindingAgent {
            config,
            model,
            registry,
        } = self.prepare_agent()?;
        let initial_messages = parse_messages(messages)?;
        let tsfn: ThreadsafeFunction<Value, ErrorStrategy::Fatal> = on_event
            .create_threadsafe_function(0, |ctx: ThreadSafeCallContext<Value>| {
                let js_value = ctx.env.to_js_value(&ctx.value)?;
                Ok(vec![js_value])
            })?;

        // Keep the reservation and active event callback alive off the JS
        // thread, so JavaScript can execute queued event and tool callbacks.
        shared_runtime().spawn(async move {
            let (handle, mut events) = AgentRun::start_with_messages(
                config,
                initial_messages,
                RunInput::text(input),
                model,
                registry,
            );
            let run = reservation.attach(handle);

            while let Some(event) = events.recv().await {
                let value = match runtime_event_to_wire_value(&event) {
                    Ok(value) => value,
                    Err(error) => {
                        run.cancel(orchest::run::Cancellation::user());
                        drop(events);
                        run.join().await;
                        tracing::error!("node event serialization failed: {error}");
                        return;
                    }
                };
                let status = tsfn.call(value, ThreadsafeFunctionCallMode::NonBlocking);
                if status != napi::Status::Ok {
                    tracing::warn!("node event callback dropped: {:?}", status);
                }
            }
            run.join().await;
        });
        Ok(())
    }

    /// Answer the request `requestId` of the active run. `payload` is the
    /// response: `{ decision: "approve" | "deny" }` or
    /// `{ decision: { type: "answer", payload } }`, optionally with
    /// `scope: "session"` to remember an approval for the session.
    #[napi(ts_args_type = "requestId: string, payload: RequestResponse")]
    pub fn respond(&self, request_id: String, payload: Value) -> napi::Result<()> {
        let response =
            orchest::bindings::parse_binding_response(payload).map_err(napi::Error::from_reason)?;
        let handle = self.run_slot.current().ok_or_else(|| {
            napi::Error::from_reason("no active run to respond to — start a run first")
        })?;
        let request_id = orchest::run::RequestId::from(request_id);
        shared_runtime()
            .block_on(handle.respond(&request_id, response))
            .map_err(|error| napi::Error::from_reason(error.to_string()))
    }

    /// Cancel the active run. `reason` is "user" (default), "timeout",
    /// "upstream", "host_disconnected" or "watcher". Returns `true` when this
    /// call cancelled the run, `false` when it was already cancelled or no
    /// run is active.
    #[napi(ts_args_type = "reason?: CancelReason, message?: string")]
    pub fn abort(&self, reason: Option<String>, message: Option<String>) -> napi::Result<bool> {
        let cancellation =
            orchest::bindings::parse_binding_cancellation(reason.as_deref(), message)
                .map_err(napi::Error::from_reason)?;
        Ok(self
            .run_slot
            .current()
            .is_some_and(|handle| handle.cancel(cancellation)))
    }

    /// What a run of this agent supports.
    #[napi(ts_return_type = "Capabilities")]
    pub fn capabilities(&self) -> napi::Result<Value> {
        serde_json::to_value(self.build_config()?.capabilities())
            .map_err(|e| napi::Error::from_reason(format!("serialize error: {e}")))
    }
}

/// Effects declared in a handler registration's options: `effects` names
/// when given, otherwise the `sideEffect` flag.
fn effects_from_options(options: Option<&Value>) -> napi::Result<orchest::tool::ToolEffects> {
    let side_effect = options
        .and_then(|o| o.get("sideEffect"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let names = match options.and_then(|o| o.get("effects")) {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            serde_json::from_value::<Vec<String>>(value.clone())
                .map_err(|_| napi::Error::from_reason("`effects` must be an array of strings"))?,
        ),
    };
    orchest::bindings::parse_binding_effects(names.as_deref(), side_effect)
        .map_err(napi::Error::from_reason)
}

fn tool_callback(
    env: &Env,
    handler: napi::JsFunction,
) -> napi::Result<ThreadsafeFunction<Value, ErrorStrategy::Fatal>> {
    let mut callback = handler
        .create_threadsafe_function(0, |ctx: ThreadSafeCallContext<Value>| {
            Ok(vec![ctx.env.to_js_value(&ctx.value)?])
        })?;
    // The run's active SDK calls keep Node alive while it waits for a tool.
    // A registered but idle tool must allow the host to exit.
    callback.unref(env)?;
    Ok(callback)
}

fn parse_messages(messages: Option<Vec<Value>>) -> napi::Result<Vec<orchest::model::Message>> {
    messages_from_wire_values(messages.unwrap_or_default())
        .map_err(|error| napi::Error::from_reason(format!("invalid `messages` entry: {error}")))
}

impl Agent {
    fn push_tool(&self, tool: Arc<dyn Tool>) -> napi::Result<()> {
        self.tools
            .lock()
            .map_err(|error| napi::Error::from_reason(error.to_string()))?
            .push(tool);
        Ok(())
    }

    fn build_registry(&self) -> napi::Result<ToolRegistry> {
        let tools = self
            .tools
            .lock()
            .map_err(|error| napi::Error::from_reason(error.to_string()))?
            .clone();
        let mut registry = ToolRegistry::new();
        for tool in tools {
            registry
                .register(tool)
                .map_err(|error| napi::Error::from_reason(error.to_string()))?;
        }
        Ok(registry)
    }

    fn prepare_agent(&self) -> napi::Result<BindingAgent> {
        let config = self.build_config()?;
        let registry = self.build_registry()?;
        let model = Arc::from(create_adapter_from_config(self.provider_config()).map_err(
            |error| napi::Error::from_reason(format!("failed to create model: {error}")),
        )?);
        Ok(BindingAgent {
            config,
            model,
            registry,
        })
    }

    fn provider_config(&self) -> ProviderRuntimeConfig {
        ProviderRuntimeConfig {
            model: self.model.clone(),
            api_key: self.api_key.clone(),
            api_key_env: self.api_key_env.clone(),
            api_url: self.api_url.clone(),
            max_tokens: self.max_tokens,
        }
    }

    fn build_config(&self) -> napi::Result<AgentConfig> {
        let budget_config =
            budget_config_from_binding(self.budget.as_ref().map(|b| BindingBudgetConfig {
                max_tokens: b.max_tokens.map(|v| v as u64),
                max_tool_calls: b.max_tool_calls.map(|v| v as u32),
                max_duration_secs: b.max_duration_secs.map(|v| v as u64),
                max_cost_usd: b.max_cost_usd,
            }));

        let normalized = normalize_provider_model(&self.model)
            .map_err(|e| napi::Error::from_reason(format!("invalid model config: {e}")))?;

        let mut config = AgentConfig::new(
            self.name.clone(),
            ModelConfig {
                spec: ModelSpec {
                    provider: normalized.provider.into(),
                    model: normalized.model.into(),
                    api_key_env: self.api_key_env.clone(),
                    api_url: self.api_url.clone(),
                    max_tokens: self.max_tokens,
                    context_window_size: None,
                },
                options: self.request_options.clone(),
            },
        );
        config.system_prompt = self.system_prompt.clone();
        config.budget = budget_config;
        config.skills = SkillsConfig {
            dir: self.skills_dir.clone(),
            allowed: self.allowed_skills.clone(),
            disclosure: match self.skill_disclosure {
                Some(false) => SkillDisclosure::Off,
                _ => SkillDisclosure::Progressive,
            },
            ..SkillsConfig::default()
        };
        config.runtime.skill_tool_policy = self.skill_tool_policy;
        config.runtime.result_schema = self.result_schema.clone();
        config.runtime.approval_mode =
            parse_binding_approval_mode(self.approval_mode.as_deref(), BindingNameStyle::Node)
                .map_err(napi::Error::from_reason)?;
        // `retry: true` opts into the recommended policy (429/5xx/timeout/
        // stream-interrupt); default stays off (None) as before.
        if self.retry.unwrap_or(false) {
            config.retry_policy = Some(RetryPolicy::recommended());
        }
        Ok(config)
    }
}

fn rust_request_options_from_js(options: RequestOptions) -> Result<RustRequestOptions, String> {
    let mut rust = RustRequestOptions::default();
    if let Some(value) = options.thinking {
        rust.thinking = parse_thinking_level(&value)?;
    }
    rust.thinking_budget_tokens = options.thinking_budget_tokens;
    if let Some(value) = options.include_thinking {
        rust.include_thinking = value;
    }
    if let Some(value) = options.compatibility_policy {
        rust.compatibility_policy = parse_compatibility_policy(&value)?;
    }
    rust.max_tokens = options.max_tokens;
    rust.temperature = options.temperature.map(|value| value as f32);
    rust.top_p = options.top_p.map(|value| value as f32);
    if let Some(value) = options.cache_policy {
        rust.cache_policy = parse_cache_policy(&value)?;
    }
    Ok(rust)
}

fn parse_thinking_level(value: &str) -> Result<ThinkingLevel, String> {
    match value {
        "off" => Ok(ThinkingLevel::Off),
        "minimal" => Ok(ThinkingLevel::Minimal),
        "low" => Ok(ThinkingLevel::Low),
        "medium" => Ok(ThinkingLevel::Medium),
        "high" => Ok(ThinkingLevel::High),
        "xhigh" => Ok(ThinkingLevel::XHigh),
        "max" => Ok(ThinkingLevel::Max),
        _ => Err(format!(
            "invalid thinking value '{value}'; expected off|minimal|low|medium|high|xhigh|max"
        )),
    }
}

fn parse_compatibility_policy(value: &str) -> Result<CompatibilityPolicy, String> {
    match value {
        "coerce" => Ok(CompatibilityPolicy::Coerce),
        "strict" => Ok(CompatibilityPolicy::Strict),
        _ => Err(format!(
            "invalid compatibilityPolicy value '{value}'; expected coerce|strict"
        )),
    }
}

fn parse_cache_policy(value: &str) -> Result<CachePolicy, String> {
    match value {
        "none" => Ok(CachePolicy::None),
        "auto" => Ok(CachePolicy::Auto),
        "long" => Ok(CachePolicy::Long),
        _ => Err(format!(
            "invalid cachePolicy value '{value}'; expected none|auto|long"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchest::bindings::{runtime_event_value_to_wire_value, to_snake_case};

    mod contract {
        use super::*;
        use orchest::events::RuntimeEvent;
        use orchest::model::{
            ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
            StopReason, StreamEvent, TokenUsage,
        };
        use orchest::run::{CancelReason, EventReceiver};
        use orchest::tool::ToolDef;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::sync::mpsc;

        /// Calls `probe` once, then answers; `hang` never answers.
        struct Model {
            hang: bool,
            calls: AtomicUsize,
        }

        #[async_trait]
        impl ModelAdapter for Model {
            fn provider_name(&self) -> &str {
                "mock"
            }
            fn model_name(&self) -> &str {
                "mock"
            }
            fn capabilities(&self) -> ModelCapabilities {
                ModelCapabilities::default()
            }
            async fn complete(
                &self,
                _messages: &[Message],
                _tools: &[ToolDef],
                _options: &RustRequestOptions,
                _tx: Option<mpsc::Sender<StreamEvent>>,
            ) -> Result<ModelResponse, ModelError> {
                if self.hang {
                    std::future::pending::<()>().await;
                }
                let calling = self.calls.fetch_add(1, Ordering::SeqCst) == 0;
                let content = if calling {
                    vec![ContentBlock::ToolUse {
                        id: "t1".into(),
                        name: "probe".into(),
                        input: serde_json::json!({}),
                    }]
                } else {
                    vec![ContentBlock::Text("done".into())]
                };
                Ok(ModelResponse {
                    content,
                    usage: TokenUsage::default(),
                    stop_reason: if calling {
                        StopReason::ToolUse
                    } else {
                        StopReason::EndTurn
                    },
                    option_adjustments: vec![],
                })
            }
        }

        fn agent() -> Agent {
            let agent = Agent::new(AgentOptions {
                name: "test-agent".into(),
                model: "claude-sonnet-4".into(),
                system_prompt: "test".into(),
                skills_dir: None,
                skill_disclosure: None,
                allowed_skills: None,
                skill_tool_policy: None,
                result_schema: None,
                api_key: Some("key".into()),
                api_key_env: None,
                api_url: None,
                max_tokens: None,
                request_options: None,
                budget: None,
                approval_mode: None,
                retry: None,
            })
            .expect("agent should construct");
            agent
                .register_tool(ToolRegistration {
                    name: "probe".into(),
                    description: "probe".into(),
                    input_schema: serde_json::json!({"type": "object"}),
                    side_effect: None,
                    effects: Some(vec!["read".into()]),
                    approval: Some("always".into()),
                    execution_mode: None,
                    commit_tool: None,
                    draft_tool: None,
                })
                .expect("tool should register");
            agent
        }

        /// Starts a run of `agent` with `model` and makes it the active run.
        fn start(agent: &Agent, hang: bool) -> EventReceiver {
            let config = agent.build_config().unwrap();
            let registry = agent.build_registry().unwrap();
            let model = Arc::new(Model {
                hang,
                calls: AtomicUsize::new(0),
            });
            let rt = shared_runtime();
            rt.block_on(async {
                let reservation = agent.run_slot.reserve().unwrap();
                let (handle, rx) = AgentRun::start(config, RunInput::text("go"), model, registry);
                reservation.attach(handle);
                rx
            })
        }

        #[test]
        fn abort_cancels_the_active_run_once() {
            let agent = agent();
            assert!(!agent.abort(None, None).unwrap());
            assert!(agent.abort(Some("bored".into()), None).is_err());

            let mut rx = start(&agent, true);
            assert!(agent.abort(None, Some("stop".into())).unwrap());
            assert!(!agent.abort(None, None).unwrap());
            let events: Vec<RuntimeEvent> = shared_runtime().block_on(async {
                let mut events = Vec::new();
                while let Some(event) = rx.recv().await {
                    events.push(event);
                }
                events
            });
            assert!(events.iter().any(|e| matches!(
                e,
                RuntimeEvent::RunAborted {
                    cancel_reason: Some(CancelReason::User),
                    ..
                }
            )));
        }

        #[test]
        fn respond_answers_requests_by_id() {
            let agent = agent();
            assert!(agent
                .respond("r".into(), serde_json::json!({"decision": "approve"}))
                .is_err());

            let mut rx = start(&agent, false);
            let rt = shared_runtime();
            let mut approved = false;
            let mut completed = false;
            while let Some(event) = rt.block_on(rx.recv()) {
                match event {
                    RuntimeEvent::ApprovalRequested { request_id, .. } => {
                        assert!(agent
                            .respond(
                                request_id.to_string(),
                                serde_json::json!({"decision": "maybe"})
                            )
                            .is_err());
                        agent
                            .respond(
                                request_id.to_string(),
                                serde_json::json!({"decision": "approve"}),
                            )
                            .unwrap();
                    }
                    RuntimeEvent::ApprovalGranted { .. } => approved = true,
                    RuntimeEvent::RunCompleted { .. } => completed = true,
                    _ => {}
                }
            }
            assert!(approved && completed);
            let caps = agent.capabilities().unwrap();
            assert_eq!(caps["lossless_events"], true);
        }
    }

    #[test]
    fn runtime_event_type_uses_snake_case_wire_format() {
        let event = serde_json::json!({
            "ModelStreamChunk": {
                "delta": { "Text": { "delta": "hello" } }
            }
        });

        let converted = runtime_event_value_to_wire_value(event);

        assert_eq!(converted["type"], "model_stream_chunk");
        assert!(converted.get("delta").is_some());
    }

    #[test]
    fn runtime_event_metadata_uses_snake_case_wire_fields() {
        let event = serde_json::json!({
            "RunAborted": {
                "reason": null
            }
        });

        let converted = runtime_event_value_to_wire_value(event);

        assert_eq!(converted["type"], "run_aborted");
        assert_eq!(converted["run_depth"], 0);
        assert!(converted["child_run_id"].is_null());
        assert!(converted.get(format!("{}{}", "run", "Depth")).is_none());
        assert!(converted.get(format!("{}{}", "child", "RunId")).is_none());
    }

    #[test]
    fn snake_case_conversion_handles_runtime_event_names() {
        assert_eq!(to_snake_case("RunStarted"), "run_started");
        assert_eq!(to_snake_case("ApprovalDenied"), "approval_denied");
        assert_eq!(to_snake_case("AsyncToolProgress"), "async_tool_progress");
    }

    #[test]
    fn node_request_options_maps_to_rust_request_options() {
        let options = rust_request_options_from_js(RequestOptions {
            thinking: Some("xhigh".into()),
            thinking_budget_tokens: Some(1024),
            include_thinking: Some(false),
            compatibility_policy: Some("strict".into()),
            max_tokens: Some(2048),
            temperature: Some(0.3),
            top_p: Some(0.7),
            cache_policy: Some("long".into()),
        })
        .expect("request options should parse");

        assert_eq!(options.thinking, ThinkingLevel::XHigh);
        assert_eq!(options.thinking_budget_tokens, Some(1024));
        assert!(!options.include_thinking);
        assert_eq!(options.compatibility_policy, CompatibilityPolicy::Strict);
        assert_eq!(options.max_tokens, Some(2048));
        assert_eq!(options.cache_policy, CachePolicy::Long);
    }

    #[test]
    fn node_request_options_rejects_invalid_enum() {
        let err = rust_request_options_from_js(RequestOptions {
            thinking: Some("very".into()),
            thinking_budget_tokens: None,
            include_thinking: None,
            compatibility_policy: None,
            max_tokens: None,
            temperature: None,
            top_p: None,
            cache_policy: None,
        })
        .expect_err("invalid enum should fail");
        assert!(err.contains("off|minimal|low|medium|high|xhigh|max"));
    }

    #[test]
    fn node_execution_mode_defaults_to_normal() {
        let mode = parse_execution_mode_node(None, None, None).expect("normal mode should parse");

        assert_eq!(mode, ToolExecutionMode::Normal);
    }

    #[test]
    fn node_execution_mode_parses_commit() {
        let mode = parse_execution_mode_node(Some("commit"), None, Some("draft_write".into()))
            .expect("commit mode should parse");

        assert_eq!(
            mode,
            ToolExecutionMode::Commit {
                draft_tool: "draft_write".into()
            }
        );
    }

    #[test]
    fn node_execution_mode_from_handler_options_accepts_camel_case() {
        let options = serde_json::json!({
            "executionMode": "draft",
            "commitTool": "commit_write"
        });

        let mode = execution_mode_from_options(Some(&options)).expect("options should parse");

        assert_eq!(
            mode,
            ToolExecutionMode::Draft {
                commit_tool: "commit_write".into()
            }
        );
    }

    #[test]
    fn node_agent_provider_config_preserves_canonical_model() {
        let agent = Agent::new(AgentOptions {
            name: "test-agent".into(),
            model: "openrouter/anthropic/claude-sonnet-4".into(),
            system_prompt: "test".into(),
            skills_dir: None,
            skill_disclosure: None,
            allowed_skills: None,
            skill_tool_policy: None,
            result_schema: None,
            api_key: Some("key".into()),
            api_key_env: None,
            api_url: Some("http://localhost".into()),
            max_tokens: Some(123),
            request_options: None,
            budget: None,
            approval_mode: None,
            retry: None,
        })
        .expect("agent should construct");
        let config = agent.provider_config();
        assert_eq!(config.model, "openrouter/anthropic/claude-sonnet-4");
        assert_eq!(config.max_tokens, Some(123));
    }

    #[test]
    fn node_agent_config_normalizes_legacy_shorthand() {
        let agent = Agent::new(AgentOptions {
            name: "test-agent".into(),
            model: "claude-sonnet-4".into(),
            system_prompt: "test".into(),
            skills_dir: None,
            skill_disclosure: None,
            allowed_skills: None,
            skill_tool_policy: None,
            result_schema: None,
            api_key: Some("key".into()),
            api_key_env: None,
            api_url: None,
            max_tokens: None,
            request_options: None,
            budget: None,
            approval_mode: None,
            retry: None,
        })
        .expect("agent should construct");
        let config = agent.build_config().expect("config should build");
        assert_eq!(config.name, "test-agent");
        assert_eq!(config.model.spec.provider, "anthropic");
        assert_eq!(config.model.spec.model, "claude-sonnet-4");
    }

    #[test]
    fn node_agent_retry_true_maps_to_recommended_policy() {
        let agent = Agent::new(AgentOptions {
            name: "test-agent".into(),
            model: "claude-sonnet-4".into(),
            system_prompt: "test".into(),
            skills_dir: None,
            skill_disclosure: None,
            allowed_skills: None,
            skill_tool_policy: None,
            result_schema: None,
            api_key: Some("key".into()),
            api_key_env: None,
            api_url: None,
            max_tokens: None,
            request_options: None,
            budget: None,
            approval_mode: None,
            retry: Some(true),
        })
        .expect("agent should construct");
        let config = agent.build_config().expect("config should build");
        let policy = config.retry_policy.expect("retry policy should be set");
        assert_eq!(policy.max_retries, 3);
    }

    #[test]
    fn node_agent_retry_default_keeps_policy_off() {
        let agent = Agent::new(AgentOptions {
            name: "test-agent".into(),
            model: "claude-sonnet-4".into(),
            system_prompt: "test".into(),
            skills_dir: None,
            skill_disclosure: None,
            allowed_skills: None,
            skill_tool_policy: None,
            result_schema: None,
            api_key: Some("key".into()),
            api_key_env: None,
            api_url: None,
            max_tokens: None,
            request_options: None,
            budget: None,
            approval_mode: None,
            retry: None,
        })
        .expect("agent should construct");
        let config = agent.build_config().expect("config should build");
        assert!(config.retry_policy.is_none());
    }
}
