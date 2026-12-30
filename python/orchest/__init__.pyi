from ._gen import (
    GenerationAsset as GenerationAsset,
    GenerationOptions as GenerationOptions,
    GenerationResult as GenerationResult,
    generate as generate,
)
from ._tts import (
    TtsAudioEvent as TtsAudioEvent,
    TtsWord as TtsWord,
    TtsWordsEvent as TtsWordsEvent,
    TtsAudioFormat as TtsAudioFormat,
    TtsContextEvent as TtsContextEvent,
    TtsDuplexStream as TtsDuplexStream,
    TtsEndEvent as TtsEndEvent,
    TtsErrorEvent as TtsErrorEvent,
    TtsFlushEvent as TtsFlushEvent,
    TtsOptions as TtsOptions,
    TtsResult as TtsResult,
    TtsStream as TtsStream,
    TtsStreamEvent as TtsStreamEvent,
    VoiceCostEstimate as VoiceCostEstimate,
    VoiceQuantity as VoiceQuantity,
    VoiceRate as VoiceRate,
    VoiceUsage as VoiceUsage,
    start_tts_duplex as start_tts_duplex,
    stream_synthesize as stream_synthesize,
    synthesize as synthesize,
)

from collections.abc import Awaitable, Callable
from typing import Any, Literal, NotRequired, TypeAlias, TypedDict


JsonValue: TypeAlias = (
    None
    | bool
    | int
    | float
    | str
    | list["JsonValue"]
    | dict[str, "JsonValue"]
)
JsonSchema: TypeAlias = dict[str, JsonValue]


class BudgetOptions(TypedDict, total=False):
    max_tokens: int
    max_tool_calls: int
    max_duration_secs: int
    max_cost_usd: float


class RequestOptions(TypedDict, total=False):
    thinking: Literal["off", "minimal", "low", "medium", "high", "xhigh", "max"]
    thinking_budget_tokens: int
    include_thinking: bool
    compatibility_policy: Literal["coerce", "strict"]
    max_tokens: int
    temperature: float
    top_p: float
    cache_policy: Literal["none", "auto", "long"]


DecisionDescription: TypeAlias = str | list[JsonValue] | dict[str, JsonValue]


class BooleanCriteria(TypedDict):
    true: DecisionDescription
    false: DecisionDescription


class BooleanQuestion(TypedDict):
    type: Literal["boolean"]
    instructions: DecisionDescription
    criteria: NotRequired[BooleanCriteria]


class ChoiceQuestion(TypedDict):
    type: Literal["choice"]
    instructions: DecisionDescription
    criteria: dict[str, DecisionDescription | None]


class ScoreQuestion(TypedDict):
    type: Literal["score"]
    instructions: DecisionDescription
    criteria: list[DecisionDescription]


DecisionQuestion: TypeAlias = BooleanQuestion | ChoiceQuestion | ScoreQuestion


class BooleanAnswer(TypedDict):
    type: Literal["boolean"]
    probability: float


class ChoiceAnswer(TypedDict):
    type: Literal["choice"]
    choice: str
    probabilities: NotRequired[dict[str, float]]
    confidence: NotRequired[float]


class ScoreAnswer(TypedDict):
    type: Literal["score"]
    score: float
    legend: NotRequired[dict[str, JsonValue]]
    probabilities: NotRequired[dict[str, float]]
    confidence: NotRequired[float]


DecisionAnswer: TypeAlias = BooleanAnswer | ChoiceAnswer | ScoreAnswer


class DecisionUsage(TypedDict):
    input_tokens: int
    output_tokens: int
    cost_usd: NotRequired[float]


class DecisionResponse(TypedDict):
    model: str
    answers: dict[str, DecisionAnswer]
    usage: NotRequired[DecisionUsage]
    id: NotRequired[str]
    provider: NotRequired[str]


class OptionAdjustment(TypedDict):
    option: str
    requested: JsonValue
    applied: JsonValue
    reason: str


class TokenUsage(TypedDict):
    input_tokens: int
    output_tokens: int
    reasoning_tokens: int
    cache_read_tokens: int
    cache_write_tokens: int
    details: dict[str, int]


class TextStreamEvent(TypedDict):
    Text: dict[str, str]


class ThinkingEndStreamEvent(TypedDict):
    ThinkingEnd: dict[str, JsonValue]


StreamEvent: TypeAlias = JsonValue


class ToolCall(TypedDict):
    id: str
    name: str
    input: JsonValue


class ToolRegistration(TypedDict):
    name: str
    description: str
    input_schema: JsonSchema
    side_effect: NotRequired[bool]
    approval: NotRequired[str]  # "never" | "when_risky" | "always"


class ToolMetadata(TypedDict):
    # Declared effects ("read", "write_workspace", "write_outside", "network",
    # "credential", "destructive", "process"); None when unknown.
    effects: list[str] | None
    approval: str
    cost_hint: JsonValue
    timeout: JsonValue
    max_output_tokens: int | None
    source: JsonValue


class ToolExecutionError(TypedDict):
    message: str
    kind: str
    retry: str
    code: str | None
    next_step: str | None


class RunStartedEvent(TypedDict):
    type: Literal["run_started"]
    run_id: str
    run_depth: int
    child_run_id: str | None


class ModelCallStartedEvent(TypedDict):
    type: Literal["model_call_started"]
    step: int
    run_depth: int
    child_run_id: str | None


class ModelStreamChunkEvent(TypedDict):
    type: Literal["model_stream_chunk"]
    delta: StreamEvent
    run_depth: int
    child_run_id: str | None


class ModelCallCompletedEvent(TypedDict):
    type: Literal["model_call_completed"]
    tokens: TokenUsage
    option_adjustments: NotRequired[list[OptionAdjustment]]
    run_depth: int
    child_run_id: str | None


class ToolCallStartedEvent(TypedDict):
    type: Literal["tool_call_started"]
    tool: str
    metadata: ToolMetadata
    input: JsonValue
    run_depth: int
    child_run_id: str | None


class ToolCallUpdateEvent(TypedDict):
    type: Literal["tool_call_update"]
    tool: str
    tool_call_id: str
    partial: JsonValue
    run_depth: int
    child_run_id: str | None


class ToolCallCompletedEvent(TypedDict):
    type: Literal["tool_call_completed"]
    tool: str
    output: JsonValue
    duration: JsonValue
    run_depth: int
    child_run_id: str | None


class ToolCallFailedEvent(TypedDict):
    type: Literal["tool_call_failed"]
    tool: str
    error: ToolExecutionError
    run_depth: int
    child_run_id: str | None


class AsyncToolStartedEvent(TypedDict):
    type: Literal["async_tool_started"]
    tool: str
    job_id: str
    run_depth: int
    child_run_id: str | None


class AsyncToolProgressEvent(TypedDict):
    type: Literal["async_tool_progress"]
    tool: str
    job_id: str
    status: JsonValue
    run_depth: int
    child_run_id: str | None


class AsyncToolCompletedEvent(TypedDict):
    type: Literal["async_tool_completed"]
    tool: str
    job_id: str
    output: JsonValue
    elapsed: JsonValue
    run_depth: int
    child_run_id: str | None


class SkillContentReadEvent(TypedDict):
    type: Literal["skill_content_read"]
    skill_name: str
    file: str
    tokens: int
    run_depth: int
    child_run_id: str | None


class PermissionDecidedEvent(TypedDict):
    type: Literal["permission_decided"]
    tool_call_id: str
    tool: str
    decision: JsonValue
    run_depth: int
    child_run_id: str | None


class ApprovalRequestedEvent(TypedDict):
    type: Literal["approval_requested"]
    request_id: str
    kind: str
    payload: JsonValue
    tool_call: ToolCall
    context: NotRequired[JsonValue]
    run_depth: int
    child_run_id: str | None


class ApprovalGrantedEvent(TypedDict):
    type: Literal["approval_granted"]
    request_id: str
    tool_call: ToolCall
    context: NotRequired[JsonValue]
    run_depth: int
    child_run_id: str | None


class ApprovalDeniedEvent(TypedDict):
    type: Literal["approval_denied"]
    request_id: str
    tool_call: ToolCall
    run_depth: int
    child_run_id: str | None


class MessageStartedEvent(TypedDict):
    type: Literal["message_started"]
    message_id: str
    step: int
    run_depth: int
    child_run_id: str | None


class MessageUpdatedEvent(TypedDict):
    type: Literal["message_updated"]
    message_id: str
    # {"type": "text" | "thinking", "text": str} or
    # {"type": "tool_use_args", "tool_use_id": str, "delta": str}
    delta: dict[str, JsonValue]
    run_depth: int
    child_run_id: str | None


class MessageEndedEvent(TypedDict):
    type: Literal["message_ended"]
    message_id: str
    content: list[JsonValue]
    stop_reason: str | None
    run_depth: int
    child_run_id: str | None


class RequestOpenedEvent(TypedDict):
    type: Literal["request_opened"]
    # {"id", "run_id", "kind", "payload", "target"}
    request: dict[str, JsonValue]
    run_depth: int
    child_run_id: str | None


# wait() only exposes the durable subset of request_opened.
class _DurableApprovalRequest(TypedDict):
    id: str
    run_id: str
    kind: Literal["durable_tool_approval"]
    payload: JsonValue
    target: JsonValue


class _DurableApprovalWait(TypedDict):
    type: Literal["request_opened"]
    request: _DurableApprovalRequest
    run_depth: int
    child_run_id: str | None


class ToolDispatchedEvent(TypedDict):
    type: Literal["tool_dispatched"]
    tool_use_id: str
    tool_name: str
    run_depth: int
    child_run_id: str | None


class ToolSettledEvent(TypedDict):
    type: Literal["tool_settled"]
    tool_use_id: str
    is_error: bool
    error_code: str | None
    run_depth: int
    child_run_id: str | None


class RequestResolvedEvent(TypedDict):
    type: Literal["request_resolved"]
    request_id: str
    kind: str
    resolution: JsonValue
    run_depth: int
    child_run_id: str | None


class BudgetWarningEvent(TypedDict):
    type: Literal["budget_warning"]
    used: JsonValue
    limit: JsonValue
    run_depth: int
    child_run_id: str | None


class RuntimeWarningEvent(TypedDict):
    type: Literal["runtime_warning"]
    message: str
    run_depth: int
    child_run_id: str | None


class SkillMissingCapabilitiesEvent(TypedDict):
    type: Literal["skill_missing_capabilities"]
    skill_name: str
    run_depth: int
    child_run_id: str | None


class SkillLoadWarningEvent(TypedDict):
    type: Literal["skill_load_warning"]
    path: str
    reason: str
    run_depth: int
    child_run_id: str | None


class ContextCompactedEvent(TypedDict):
    type: Literal["context_compacted"]
    removed_messages: int
    summary_tokens: int
    run_depth: int
    child_run_id: str | None


class ChildRunEvent(TypedDict):
    type: Literal["child_run_event"]
    child_run_id: str
    run_depth: int
    event: "RuntimeEvent"


class SubAgentStartedEvent(TypedDict):
    type: Literal["sub_agent_started"]
    parent_run_id: str
    child_run_id: str
    config_summary: JsonValue
    run_depth: int


class SubAgentCompletedEvent(TypedDict):
    type: Literal["sub_agent_completed"]
    child_run_id: str
    output: JsonValue
    budget_used: JsonValue
    run_depth: int


class SubAgentFailedEvent(TypedDict):
    type: Literal["sub_agent_failed"]
    child_run_id: str
    error: str
    run_depth: int


class RunCompletedEvent(TypedDict):
    type: Literal["run_completed"]
    output: JsonValue
    # Why the completing model call stopped: "EndTurn" means `output` is
    # complete; "MaxTokens" means it is truncated — continue generation,
    # retry with a larger token budget, or fail; do not persist as-is.
    stop_reason: str
    run_depth: int
    child_run_id: str | None


class ModelFailureDiagnostic(TypedDict):
    source: Literal["model"]
    stage: Literal["transport", "timeout", "http", "stream"]
    status: int | None
    category: str | None
    parameter: str | None
    retry_after_secs: int | None

class ToolBatchDiagnostic(TypedDict):
    source: Literal["tool_batch"]
    category: Literal[
        "stop_reason_mismatch", "tool_choice_mismatch", "parallel_not_allowed",
        "missing_id", "duplicate_id", "missing_name", "invalid_arguments",
        "invalid_schema", "unavailable_tool",
    ]
    tool: str | None
    call_index: int | None
    schema_path: str | None
    executed: Literal[False]

class RunFailedEvent(TypedDict):
    diagnostic: NotRequired[ModelFailureDiagnostic | ToolBatchDiagnostic]
    type: Literal["run_failed"]
    error: str
    # Structured failure classification: "BudgetExceeded" (budget guard
    # fired), "MaxStepsReached" (step ceiling hit),
    # "ContextWindowExceeded" (request too large), or "Other" (anything
    # else, including events emitted before this field existed). Dispatch
    # on this, not on `error` text.
    kind: str
    run_depth: int
    child_run_id: str | None


class RunRestartedEvent(TypedDict):
    type: Literal["run_restarted"]
    attempt: int
    run_depth: int
    child_run_id: str | None


class RunAbortedEvent(TypedDict):
    type: Literal["run_aborted"]
    reason: str | None
    # "user" | "timeout" | "upstream" | "host_disconnected" | "watcher";
    # None when the supervisor gave up on a crashed worker.
    cancel_reason: CancelReason | None
    run_depth: int
    child_run_id: str | None


class ProcessesTerminatedEvent(TypedDict):
    type: Literal["processes_terminated"]
    terminated: int | None
    error: str | None
    run_depth: int
    child_run_id: str | None


class EventsDroppedEvent(TypedDict):
    type: Literal["events_dropped"]
    subscriber_id: int
    count: int
    from_seq: int
    to_seq: int
    run_depth: int
    child_run_id: str | None


class ModelRetryEvent(TypedDict):
    diagnostic: NotRequired[ModelFailureDiagnostic]
    type: Literal["model_retry"]
    attempt: int
    error: str
    next_delay: dict[str, int]
    run_depth: int
    child_run_id: str | None


class ToolCallRetryEvent(TypedDict):
    type: Literal["tool_call_retry"]
    tool: str
    attempt: int
    previous_error: JsonValue
    next_delay: dict[str, int]
    run_depth: int
    child_run_id: str | None


class ToolCallBatchStartedEvent(TypedDict):
    type: Literal["tool_call_batch_started"]
    batch_id: str
    tool_count: int
    run_depth: int
    child_run_id: str | None


class ToolCallBatchItemStartedEvent(TypedDict):
    type: Literal["tool_call_batch_item_started"]
    batch_id: str
    tool: str
    requested_order: int
    run_depth: int
    child_run_id: str | None


class ToolCallBatchItemCompletedEvent(TypedDict):
    type: Literal["tool_call_batch_item_completed"]
    batch_id: str
    tool: str
    requested_order: int
    completion_order: int
    run_depth: int
    child_run_id: str | None


class SubAgentEvent(TypedDict):
    type: Literal["sub_agent_event"]
    parent_run_id: str
    child_run_id: str
    event: "RuntimeEvent"
    run_depth: int


class HookPanickedEvent(TypedDict):
    type: Literal["hook_panicked"]
    hook_name: str
    message: str
    run_depth: int
    child_run_id: str | None


class AgentUpdatedEvent(TypedDict):
    type: Literal["agent_updated"]
    previous_agent: str
    new_agent: str
    run_depth: int
    child_run_id: str | None


RuntimeEvent: TypeAlias = (
    RunStartedEvent
    | ModelCallStartedEvent
    | ModelStreamChunkEvent
    | ModelCallCompletedEvent
    | MessageStartedEvent
    | MessageUpdatedEvent
    | MessageEndedEvent
    | ToolDispatchedEvent
    | ToolSettledEvent
    | ToolCallStartedEvent
    | ToolCallUpdateEvent
    | ToolCallCompletedEvent
    | ToolCallFailedEvent
    | AsyncToolStartedEvent
    | AsyncToolProgressEvent
    | AsyncToolCompletedEvent
    | SkillContentReadEvent
    | PermissionDecidedEvent
    | ApprovalRequestedEvent
    | ApprovalGrantedEvent
    | ApprovalDeniedEvent
    | RequestOpenedEvent
    | _DurableApprovalWait
    | RequestResolvedEvent
    | BudgetWarningEvent
    | RuntimeWarningEvent
    | SkillMissingCapabilitiesEvent
    | SkillLoadWarningEvent
    | ContextCompactedEvent
    | ChildRunEvent
    | SubAgentStartedEvent
    | SubAgentCompletedEvent
    | SubAgentFailedEvent
    | RunRestartedEvent
    | RunAbortedEvent
    | ProcessesTerminatedEvent
    | EventsDroppedEvent
    | RunCompletedEvent
    | RunFailedEvent
    | ModelRetryEvent
    | ToolCallRetryEvent
    | ToolCallBatchStartedEvent
    | ToolCallBatchItemStartedEvent
    | ToolCallBatchItemCompletedEvent
    | SubAgentEvent
    | HookPanickedEvent
    | AgentUpdatedEvent
)

class AgentError(Exception):
    code: str | None
    def __init__(self, message: str, code: str | None = None) -> None: ...

class BudgetExceededError(AgentError): ...
class ApprovalDeniedError(AgentError): ...
class ModelError(AgentError):
    provider: str | None
    model: str | None
    status: int | None
    retry_after_secs: int | None
    upstream: object | None
    diagnostic_metadata: object | None
    def __init__(
        self,
        message: str,
        code: str | None = None,
        *,
        provider: str | None = None,
        model: str | None = None,
        status: int | None = None,
        retry_after_secs: int | None = None,
        upstream: object | None = None,
        diagnostic_metadata: object | None = None,
    ) -> None: ...
class ToolError(AgentError): ...
class SkillError(AgentError): ...

def complete(
    model: str,
    user: str,
    system: str | None = None,
    api_key: str | None = None,
    api_key_env: str | None = None,
    api_url: str | None = None,
    json_mode: bool = False,
    retry: bool = False,
    request_options: RequestOptions | None = None,
) -> str: ...

def decide(
    *,
    model: str,
    state: JsonValue,
    questions: dict[str, DecisionQuestion],
    api_key: str | None = None,
    api_key_env: str | None = None,
    api_url: str | None = None,
    timeout_ms: int | None = None,
) -> DecisionResponse: ...

def transcribe(
    audio: bytes,
    format: str,
    language: str | None = None,
    provider: str | None = None,
    model: str | None = None,
    api_key: str | None = None,
    api_key_env: str | None = None,
    api_url: str | None = None,
    options: dict[str, Any] | None = None,
) -> str: ...

class AsrContextMessage(TypedDict):
    role: Literal["user", "assistant"]
    text: str


class AsrDraftEvent(TypedDict):
    kind: Literal["draft"]
    text: str
    segment_id: str | None

class AsrStableEvent(TypedDict):
    kind: Literal["stable"]
    text: str
    segment_id: str | None
    update: Literal["append", "snapshot"]

class AsrTurnEvent(TypedDict):
    kind: Literal["turn"]
    segment_id: str | None

class AsrSessionStartedEvent(TypedDict):
    kind: Literal["session_started"]
    session_id: str | None

class AsrRouteSelectedEvent(TypedDict):
    kind: Literal["route_selected"]
    provider: str
    model: str

class AsrSessionClosedEvent(TypedDict):
    kind: Literal["session_closed"]

class AsrErrorEvent(TypedDict):
    kind: Literal["error"]
    code: str | None
    message: str
    fatal: bool
    # "finalize" when the error answers finalize(); such an error is non-fatal
    operation: str | None
    # the upstream's own error detail ({"code", "message", ...}), when it sent one
    upstream: dict[str, object] | None

class AsrExtrasEvent(TypedDict):
    kind: Literal["extras"]
    data: JsonValue

AsrStreamEvent: TypeAlias = (
    AsrDraftEvent
    | AsrStableEvent
    | AsrTurnEvent
    | AsrSessionStartedEvent
    | AsrRouteSelectedEvent
    | AsrSessionClosedEvent
    | AsrErrorEvent
    | AsrExtrasEvent
)

class AsrStream:
    async def send_audio(self, audio: bytes) -> None: ...
    async def finalize(self) -> None: ...
    def cancel(self) -> None: ...
    def finish(self) -> None: ...
    async def wait(self) -> None: ...

async def start_asr_stream(
    *,
    format: str,
    sample_rate: int,
    on_event: Callable[[AsrStreamEvent], None],
    language: str | None = None,
    provider: str | None = None,
    model: str | None = None,
    api_key: str | None = None,
    api_key_env: str | None = None,
    api_url: str | None = None,
    context: list[AsrContextMessage] | None = None,
    options: dict[str, Any] | None = None,
) -> AsrStream: ...

CancelReason: TypeAlias = Literal["user", "timeout", "upstream", "host_disconnected", "watcher"]
ApprovalScope: TypeAlias = Literal["once", "session"]
Enforcement: TypeAlias = Literal["none", "soft", "hard"]
ToolEffect: TypeAlias = Literal[
    "read", "write_workspace", "write_outside", "network", "credential", "destructive", "process"
]


class ApproveRequest(TypedDict):
    type: Literal["approve"]


class DenyRequest(TypedDict):
    type: Literal["deny"]
    reason: NotRequired[str | None]


class AnswerRequest(TypedDict):
    type: Literal["answer"]
    payload: JsonValue


class RequestResponse(TypedDict):
    decision: Literal["approve", "deny"] | ApproveRequest | DenyRequest | AnswerRequest
    scope: NotRequired[ApprovalScope]
    session_rules: NotRequired[JsonValue]


class EnforcementFacts(TypedDict):
    backend: str | None
    isolation: Enforcement
    permission_gate: Enforcement
    code_execution: Enforcement | None
    read_only: Enforcement


class Capabilities(TypedDict):
    session_inspection: bool
    conditional_resume: bool
    durable_approval: bool
    reliable_input: bool
    resume: bool
    preemptive_cancel: bool
    approval_scopes: list[ApprovalScope]
    builtin_request_kinds: list[str]
    host_request_kinds: bool
    parallel_tools: bool
    delegation: bool
    effects: list[ToolEffect]
    enforcement: EnforcementFacts
    lossless_events: bool


class AttemptStarted(TypedDict):
    kind: Literal["attempt_started"]
    attempt_id: str
    run_id: str
    step: int
    ordinal: int
    purpose: Literal["agent_step", "compaction_summary"]
    provider: str | None
    model: str | None


class AttemptFinished(TypedDict):
    kind: Literal["attempt_finished"]
    attempt_id: str
    run_id: str
    step: int
    outcome: Literal["returned", "adapter_error", "cancelled"]


AttemptMetadata: TypeAlias = AttemptStarted | AttemptFinished


class AttemptPage(TypedDict):
    records: list[AttemptMetadata]
    next_cursor: str | None
    invalid_records: int
    expired_records: int
    observed_drops: int


class AttemptReader:
    async def read(self, cursor: str | None = None, *, limit: int | None = None) -> AttemptPage: ...
    async def revoke(self) -> None: ...


class EvidenceStore:
    @staticmethod
    async def open(path: str) -> EvidenceStore: ...
    async def authorize(self, sqlite_path: str, session_id: str) -> AttemptReader: ...


class ExecutionDescription(TypedDict, total=False):
    model: str
    window: int
    tools: dict[str, str | None]
    authorization_domain: str
    policy_revision: str


class Observation(TypedDict):
    scope: str
    session_id: str
    instance: str
    seq: int


class SessionInspection(TypedDict):
    approvals: NotRequired[list[ApprovalView]]
    schema: str
    session_id: str
    observation: Observation | None
    observed_seq: int
    durable_seq: int | None
    start_seq: int
    run_id: str
    agent: str
    terminal: dict[str, Any] | None
    last_completed_step: int | None
    open_step: int | None
    open_step_seq: int | None
    calls: list[dict[str, Any]]
    requests: list[dict[str, Any]]
    usage: dict[str, Any]
    configuration: dict[str, Any]


class InputAddress(TypedDict):
    scope: str
    instance: str
    session_id: str


class ResultQuery(TypedDict):
    address: InputAddress
    after: NotRequired[int]
    through: NotRequired[int | None]


class _Completed(TypedDict):
    kind: Literal["completed"]
    output: Any
    stop_reason: str | dict[str, str]


class _Failed(TypedDict):
    kind: Literal["failed"]
    failure_kind: Literal["BudgetExceeded", "MaxStepsReached", "ContextWindowExceeded", "Other"]


class _Aborted(TypedDict):
    kind: Literal["aborted"]
    cancel_reason: CancelReason | None


class CommittedResult(TypedDict):
    seq: int
    start_seq: int
    work_seq: int | None
    outcome: _Completed | _Failed | _Aborted


class _ResultPage(TypedDict):
    kind: Literal["page"]
    address: InputAddress
    through: int
    results: list[CommittedResult]


class _ReadError(TypedDict):
    kind: Literal["error"]
    error: Literal["invalid", "stale", "unsupported", "unconfirmed", "storage_missing",
                   "session_missing", "empty_log", "corrupt_log", "unsupported_schema",
                   "permission_denied", "read_conflict", "storage_error"]


CommittedResults: TypeAlias = _ResultPage | _ReadError


class InputStatus(TypedDict):
    state: Literal["accepted", "included", "withdrawn", "completed", "failed", "cancelled"]
    accepted: int
    work: int | None
    launch: int | None
    step: int | None
    included: int | None
    terminal: int | None


class InputReceipt(TypedDict):
    address: InputAddress
    observed: int
    durable: int | None
    active: int | None
    status: InputStatus | None
    pending: bool


class InputResult(TypedDict):
    receipt: NotRequired[InputReceipt]
    error: NotRequired[Literal["unsupported", "busy", "stale", "conflict", "missing",
                              "invalid", "closed", "included", "corrupt", "storage", "pending"]]


class InputRequest(TypedDict):
    address: NotRequired[InputAddress]
    command: Literal["inspect"] | dict[str, Any]


class ApprovalKey(TypedDict):
    address: InputAddress
    request: str
    revision: int

ApprovalAction = Literal["approve", "deny", "cancel"]

class ApprovalReply(TypedDict):
    key: ApprovalKey
    action: ApprovalAction
    audit: str

class ApprovalView(TypedDict):
    key: ApprovalKey
    work: int
    launch: int
    step: int
    call: str
    expires_ms: int
    decision: ApprovalAction | None
    decided_ms: int | None
    cancelled_ms: int | None
    dispatch: int | None
    result: int | None
    stage: Literal["unconfirmed", "waiting", "revalidate", "denied", "expired", "cancelled", "unknown", "settled"]

class ApprovalReport(TypedDict):
    observation: Observation
    durable_seq: int | None
    approvals: list[ApprovalView]

class ApprovalResult(TypedDict, total=False):
    report: ApprovalReport
    decision: ApprovalView
    error: Literal["unsupported", "busy", "stale", "conflict", "expired", "closed", "pending", "invalid", "storage", "arguments"]

class DurableApproval(TypedDict):
    directory: str
    ttl_ms: int
    key: NotRequired[ApprovalKey]

class ContextResource(TypedDict):
    scope: str
    object: str
    generation: str
    revision: str
    range: str

class ContextRead(TypedDict):
    tool: str
    input: object
    resource: ContextResource
    text_sha256: str

class ContextValue(TypedDict):
    resource: ContextResource
    text: str

class ContextReplacement(TypedDict):
    previous: ContextResource
    current: ContextResource

class ContextEvidence(TypedDict):
    result_seq: int
    depends_on: list[ContextResource]
    valid_until_ms: int

class ContextFacts(TypedDict, total=False):
    reads: list[ContextRead]
    values: list[ContextValue]
    current: list[ContextResource]
    replacements: list[ContextReplacement]
    invalid_ranges: list[tuple[ContextResource, list[str]]]
    evidence: list[ContextEvidence]

class ContextOptions(TypedDict):
    allow_history: bool
    allow_summary: NotRequired[bool]
    allow_fork: NotRequired[bool]
    required: NotRequired[list[ContextResource]]
    require_current: NotRequired[list[ContextResource]]
    facts: NotRequired[ContextFacts]

class SessionOptions(TypedDict):
    context: NotRequired[ContextOptions]
    durable_approval: NotRequired[DurableApproval]
    description: NotRequired[ExecutionDescription]
    observation: NotRequired[Observation]
    evidence: NotRequired[EvidenceStore]
    sqlite_path: str
    session_id: str


async def reliable_input(session: SessionOptions, request: InputRequest) -> InputResult: ...
async def approval_session(session: SessionOptions, reply: ApprovalReply | None = None) -> ApprovalResult: ...
async def read_results(session: SessionOptions, query: ResultQuery) -> CommittedResults: ...
async def inspect_session(session: SessionOptions) -> SessionInspection: ...

class Run:
    def __aiter__(self) -> Run: ...
    async def __anext__(self) -> RuntimeEvent: ...
    async def __aenter__(self) -> Run: ...
    async def __aexit__(self, *exc_info: object) -> None: ...
    def cancel(self, reason: CancelReason | None = None, message: str | None = None) -> bool: ...
    async def respond(self, request_id: str, payload: RequestResponse) -> None: ...
    async def reliable_input(self, request: InputRequest) -> InputResult: ...

    def capabilities(self) -> Capabilities: ...
    async def wait(self) -> RunCompletedEvent | RunFailedEvent | RunAbortedEvent | _DurableApprovalWait: ...
    async def aclose(self) -> None: ...

class Agent:
    def __init__(
        self,
        name: str,
        model: str,
        system_prompt: str,
        skills_dir: str | None = None,
        budget: BudgetOptions | None = None,
        api_url: str | None = None,
        api_key: str | None = None,
        api_key_env: str | None = None,
        max_tokens: int | None = None,
        request_options: RequestOptions | None = None,
        approval_mode: str | None = None,
        skill_disclosure: bool | None = None,
        # True enables the recommended model retry policy (429 / 5xx /
        # timeout / stream-interrupt, 3 retries, exponential backoff
        # 1s→30s with jitter). Default: no retries.
        retry: bool | None = None,
        *,
        allowed_skills: list[str] | None = None,
        skill_tool_policy: Literal["full", "load_only"] | None = None,
        result_schema: dict[str, Any] | None = None,
    ) -> None: ...
    def set_api_url(self, api_url: str | None) -> None: ...
    def tool(
        self,
        func: Callable[..., Any] | None = None,
        side_effect: bool = False,
        approval: str | None = None,
        execution_mode: str | None = None,
        commit_tool: str | None = None,
        draft_tool: str | None = None,
        # Declared effects ("read", "write_workspace", "write_outside",
        # "network", "credential", "destructive", "process"); overrides
        # side_effect when given.
        effects: list[str] | None = None,
    ) -> Callable[..., Any]: ...
    def register_tool(
        self,
        func: Callable[..., Any],
        side_effect: bool = False,
        approval: str | None = None,
        execution_mode: str | None = None,
        commit_tool: str | None = None,
        draft_tool: str | None = None,
        effects: list[str] | None = None,
    ) -> None: ...
    def register_agent_tool(
        self,
        name: str,
        description: str,
        agent: Agent,
        input_key: str | None = None,
    ) -> None: ...
    def register_write_file_tool(self, approval: str | None = None) -> None: ...
    # `messages` (optional): prior conversation as a list of core Message
    # dicts (same serde shape as session snapshots, e.g.
    # {"role": "user", "content": [{"Text": "..."}]}); forwarded to
    # AgentRun.start_with_messages as the run's initial history.
    def start_run(
        self, input: str, messages: list[dict[str, Any]] | None = None,
        *, session: SessionOptions | None = None,
    ) -> Awaitable[Run]: ...
    def resume_session(
        self, session: SessionOptions, input: str | None = None
    ) -> Awaitable[Run]: ...
    def run_sync(self, input: str, messages: list[dict[str, Any]] | None = None) -> list[RuntimeEvent]: ...
    def run(self, input: str, messages: list[dict[str, Any]] | None = None) -> list[RuntimeEvent]: ...
    def run_stream(self, input: str, on_event: Callable[[RuntimeEvent], None], messages: list[dict[str, Any]] | None = None) -> None: ...
    # Answer request `request_id` of the active run, e.g.
    # {"decision": "approve"}, {"decision": "deny"},
    # {"decision": {"type": "answer", "payload": ...}}, optionally with
    # "scope": "session".
    def respond(self, request_id: str, payload: dict[str, Any]) -> None: ...
    # Cancel the active run; reason is "user" (default), "timeout",
    # "upstream", "host_disconnected" or "watcher". True when this call
    # cancelled it.
    def abort(self, reason: str | None = None, message: str | None = None) -> bool: ...
    # What a run of this agent supports (resume, preemptive_cancel,
    # approval_scopes, request kinds, parallel_tools, delegation, effects,
    # enforcement, lossless_events).
    def capabilities(self) -> dict[str, Any]: ...

__all__: list[str]
