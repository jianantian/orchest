use crate::model::ContentBlock;
use crate::session::{SessionEvent, SessionEventKind as K, SessionLog, SessionMeta};
use serde::{Deserialize, Serialize};

/// Stable codes. Never wrap a backend error or untrusted log fragment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum InspectionError {
    #[error("storage_missing")]
    StorageMissing,
    #[error("session_missing")]
    SessionMissing,
    #[error("empty_log")]
    EmptyLog,
    #[error("corrupt_log")]
    CorruptLog,
    #[error("unsupported_schema")]
    UnsupportedSchema,
    #[error("permission_denied")]
    PermissionDenied,
    #[error("read_conflict")]
    ReadConflict,
    #[error("storage_error")]
    StorageError,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallState {
    Recorded,
    Dispatched,
    Settled,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Call {
    pub start_seq: u64,
    pub step_seq: u64,
    pub id: String,
    pub state: CallState,
    pub dispatch_seq: Option<u64>,
    pub result_seq: Option<u64>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub start_seq: u64,
    pub opened_seq: u64,
    pub id: String,
    pub resolved_seq: Option<u64>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    Failed,
    Aborted,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Terminal {
    pub seq: u64,
    pub kind: Outcome,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionInspection {
    /// Generic readers have no trusted clock. Use approval::inspect for actionable status.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approvals: Vec<crate::session::approval::View>,
    pub configuration: super::ConfigurationDiff,
    pub usage: super::UsageReport,
    pub observation: Option<super::Observation>,
    pub durable_seq: Option<u64>,
    pub schema: String,
    pub session_id: String,
    pub observed_seq: u64,
    pub start_seq: u64,
    pub run_id: String,
    pub agent: String,
    pub terminal: Option<Terminal>,
    pub last_completed_step: Option<u32>,
    pub open_step: Option<u32>,
    pub open_step_seq: Option<u64>,
    pub calls: Vec<Call>,
    pub requests: Vec<Request>,
}

impl SessionInspection {
    /// Fold events supplied by the owner of a validated storage snapshot.
    pub fn from_events(
        id: &str,
        meta: &SessionMeta,
        events: Vec<SessionEvent>,
    ) -> Result<Self, InspectionError> {
        Self::compare_events(id, meta, events, None)
    }
    pub(super) fn compare_events(
        id: &str,
        meta: &SessionMeta,
        events: Vec<SessionEvent>,
        current: Option<&super::ExecutionDescription>,
    ) -> Result<Self, InspectionError> {
        use InspectionError::*;
        meta.check_schema().map_err(|_| UnsupportedSchema)?;
        if meta.session_id != id {
            return Err(CorruptLog);
        }
        if !matches!(events.first().ok_or(EmptyLog)?.kind, K::RunStarted { .. })
            || events
                .iter()
                .any(|e| matches!(e.kind, K::StepEnded { step: u32::MAX, .. }))
        {
            return Err(CorruptLog);
        }
        let log = SessionLog::from_events(events).map_err(|_| CorruptLog)?;
        let p = log.projection();
        let mut report = Self {
            approvals: p
                .approvals
                .records
                .iter()
                .map(|r| r.view(false, None))
                .collect(),
            configuration: Default::default(),
            usage: super::UsageReport::fold(log.events()),
            observation: None,
            durable_seq: None,
            schema: meta.schema_version.clone(),
            session_id: id.into(),
            observed_seq: log.next_seq() - 1,
            start_seq: 0,
            run_id: p.run_id.ok_or(CorruptLog)?.to_string(),
            agent: p.agent_name.clone().ok_or(CorruptLog)?,
            terminal: None,
            last_completed_step: None,
            open_step: p.open_step,
            open_step_seq: None,
            calls: vec![],
            requests: vec![],
        };
        for e in log.events() {
            let seq = e.seq;
            match &e.kind {
                K::RunStarted { .. } => {
                    report.start_seq = seq;
                    report.terminal = None;
                    report.last_completed_step = None;
                    report.open_step_seq = None;
                }
                K::InputV1 {
                    fact: crate::session::input::Fact::Included { .. },
                } => report.terminal = None,
                K::StepStarted { .. } => report.open_step_seq = Some(seq),
                K::StepEnded { step, .. } => {
                    report.last_completed_step = Some(*step);
                    report.open_step_seq = None;
                }
                K::StepInterrupted { .. } => report.open_step_seq = None,
                K::RunEnded { .. } | K::RunFailed { .. } | K::RunAborted { .. } => {
                    let kind = match e.kind {
                        K::RunEnded { .. } => Outcome::Completed,
                        K::RunFailed { .. } => Outcome::Failed,
                        _ => Outcome::Aborted,
                    };
                    report.terminal = Some(Terminal { seq, kind });
                }
                K::AssistantMessage { content } => {
                    // Seeded conversation history has no execution step.
                    if let Some(step_seq) = report.open_step_seq {
                        for block in content {
                            if let ContentBlock::ToolUse { id, .. } = block {
                                report.calls.push(Call {
                                    start_seq: report.start_seq,
                                    step_seq,
                                    id: id.clone(),
                                    state: CallState::Recorded,
                                    dispatch_seq: None,
                                    result_seq: None,
                                });
                            }
                        }
                    }
                }
                K::ToolDispatched { tool_use_id, .. } | K::ToolResult { tool_use_id, .. } => {
                    let step_seq = report.open_step_seq.ok_or(CorruptLog)?;
                    let call = report
                        .calls
                        .iter_mut()
                        .rev()
                        .find(|c| {
                            c.step_seq == step_seq && c.id == *tool_use_id && c.result_seq.is_none()
                        })
                        .ok_or(CorruptLog)?;
                    if matches!(e.kind, K::ToolResult { .. }) {
                        call.result_seq = Some(seq);
                        call.state = CallState::Settled;
                    } else {
                        call.dispatch_seq = Some(seq);
                        call.state = CallState::Dispatched;
                    }
                }
                K::RequestOpened { request } => report.requests.push(Request {
                    start_seq: report.start_seq,
                    opened_seq: seq,
                    id: request.id.to_string(),
                    resolved_seq: None,
                }),
                K::RequestResolved { request_id, .. } => {
                    if let Some(r) = report
                        .requests
                        .iter_mut()
                        .rev()
                        .find(|r| r.id == request_id.as_str() && r.resolved_seq.is_none())
                    {
                        r.resolved_seq = Some(seq);
                    }
                }
                _ => {}
            }
        }
        let latest = log
            .events()
            .iter()
            .rev()
            .take_while(|e| !matches!(e.kind, K::RunStarted { .. } | K::Handoff { .. }))
            .find_map(|e| match &e.kind {
                K::ExecutionDescribed { fingerprint } => Some((e.seq, fingerprint)),
                _ => None,
            });
        report.configuration.source_seq = latest.map(|x| x.0);
        if let Some(now) = current {
            report.configuration = super::ConfigurationDiff::between(
                latest.map(|x| x.1),
                now,
                report.configuration.source_seq,
            );
        }
        Ok(report)
    }
}

impl InspectionError {
    pub fn code(self) -> &'static str {
        match self {
            Self::StorageMissing => "storage_missing",
            Self::SessionMissing => "session_missing",
            Self::EmptyLog => "empty_log",
            Self::CorruptLog => "corrupt_log",
            Self::UnsupportedSchema => "unsupported_schema",
            Self::PermissionDenied => "permission_denied",
            Self::ReadConflict => "read_conflict",
            Self::StorageError => "storage_error",
        }
    }
}
