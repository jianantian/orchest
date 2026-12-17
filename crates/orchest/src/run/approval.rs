use super::{
    actor::{write_locked, AgentRunState},
    PendingRequest, RequestId, RequestKind, RequestTarget,
};
use crate::{
    session::{
        approval::{ApprovalError as E, Fact, Key, Wait},
        input::persistence,
        SessionEventKind as K,
    },
    tool::ToolCall,
};

pub(super) async fn park(state: &mut AgentRunState, call: &ToolCall) -> Result<PendingRequest, E> {
    let opts = state
        .config
        .durable_approval
        .as_ref()
        .ok_or(E::Unsupported)?;
    let b = state.session.as_ref().ok_or(E::Unsupported)?;
    if state.config.session_writer.get().is_none()
        || b.store.guarded_reader().is_none()
        || !b.store.reliable_inputs()
    {
        return Err(E::Unsupported);
    }
    let execution = state.config.execution_description.fingerprint();
    if !execution.permits_reuse(&execution, &call.name) || opts.ttl_ms == 0 {
        return Err(E::Unsupported);
    }
    let (reference, digest) = opts.save(&call.input).await?;
    let mut dirty = b.gate.dirty.lock().await;
    b.sync_inputs(&mut state.log, &mut dirty).await?;
    let (info, _) = persistence::load(&*b.store, &b.session_id, None).await?;
    if info.pending {
        return Err(E::Pending);
    }
    let p = state.log.projection();
    let work = p.inputs.work().ok_or(E::Unsupported)?;
    let id = RequestId::new(state.run_id, p.requests_opened + 1);
    let key = Key {
        address: info.address,
        request: id.clone(),
        revision: state.log.next_seq(),
    };
    let expires_ms = (opts.clock)()
        .and_then(|t| t.checked_add(opts.ttl_ms))
        .ok_or(E::Unsupported)?;
    let wait = Wait {
        key: key.clone(),
        work,
        launch: p.approvals.launch,
        step: p.step,
        call: call.id.clone(),
        tool: call.name.clone(),
        attempt: 1,
        expires_ms,
        execution,
        reference,
        digest,
        budget: state.budget.usage().clone(),
    };
    state.log.append(K::ApprovalV1 {
        fact: Fact::AwaitFirst(Box::new(wait)),
    });
    write_locked(b, &mut state.log)
        .await
        .map_err(|_| E::Pending)?;
    Ok(PendingRequest {
        id,
        run_id: state.run_id,
        kind: RequestKind::new(RequestKind::DURABLE_APPROVAL),
        payload: serde_json::json!({"key":key,"expires_ms":expires_ms}),
        target: RequestTarget::ToolCall {
            tool_use_id: call.id.clone(),
            tool_name: call.name.clone(),
        },
    })
}

use super::{actor::SessionBinding, AgentConfig};
use crate::session::{approval::Stage, inspection::Observation, SessionError, SessionLog};

pub(super) async fn takeover(
    b: &SessionBinding,
    config: &AgentConfig,
    key: Key,
    condition: Observation,
) -> Result<SessionLog, SessionError> {
    let opts = config.durable_approval.as_ref().ok_or(E::Unsupported)?;
    if config.session_writer.get().is_none()
        || b.store.guarded_reader().is_none()
        || !b.store.writable()
    {
        return Err(E::Unsupported.into());
    }
    let (info, log) = persistence::load(&*b.store, &b.session_id, Some(&key.address))
        .await
        .map_err(E::from)?;
    if info.pending {
        return Err(E::Pending.into());
    }
    if condition.seq != info.observed
        || condition.instance != info.address.instance
        || condition.session_id != b.session_id
        || condition.scope != info.address.scope
    {
        return Err(SessionError::StaleObservation);
    }
    let r = log.projection().approvals.current().ok_or(E::Closed)?;
    if r.wait.key != key {
        return Err(E::Stale.into());
    }
    match r.view(true, (opts.clock)()).stage {
        Stage::Waiting => return Err(SessionError::ApprovalRequired),
        Stage::Unconfirmed => return Err(E::Pending.into()),
        _ => (),
    }
    if log.projection().unanswered.len() > 1 {
        return Err(E::Unsupported.into());
    }
    Ok(log)
}

pub(super) async fn prepare(state: &mut AgentRunState) -> Result<Option<ToolCall>, E> {
    let opts = state
        .config
        .durable_approval
        .as_ref()
        .ok_or(E::Unsupported)?;
    let p = state.log.projection();
    let r = p.approvals.current().ok_or(E::Closed)?;
    let w = &r.wait;
    if r.result.is_some() {
        return Ok(None);
    }
    let code = match r.view(true, (opts.clock)()).stage {
        Stage::Revalidate => {
            let fingerprint = state.config.execution_description.fingerprint();
            if !fingerprint.permits_reuse(&w.execution, &w.tool) {
                "APPROVAL_INVALIDATED"
            } else if state.budget.check().is_some() || p.step >= state.config.runtime.max_steps {
                "BUDGET_EXCEEDED"
            } else {
                if state.registry.get(&w.tool).is_none() {
                    return Err(E::Unsupported);
                }
                let input = opts.read(w).await?;
                return Ok(Some(ToolCall {
                    id: w.call.clone(),
                    name: w.tool.clone(),
                    input,
                }));
            }
        }
        Stage::Unknown => "TOOL_OUTCOME_UNKNOWN",
        Stage::Denied => "APPROVAL_DENIED",
        Stage::Cancelled => "APPROVAL_CANCELLED",
        Stage::Expired => "APPROVAL_TIMEOUT",
        _ => return Err(E::Pending),
    };
    let error = crate::tool::ToolError::fatal("durable approval did not authorize dispatch")
        .with_code(code);
    state.log.append(K::ToolResult {
        tool_use_id: w.call.clone(),
        content: super::tool_exec::tool_error_result(&error),
    });
    Ok(None)
}

/// Recheck after async preparation and permission notifications. A marker
/// which may have committed is never retried by this worker.
pub(super) async fn dispatch(state: &mut AgentRunState) -> Result<(), E> {
    let b = state.session.as_ref().ok_or(E::Unsupported)?;
    let mut dirty = b.gate.dirty.lock().await;
    b.sync_inputs(&mut state.log, &mut dirty).await?;
    let r = state
        .log
        .projection()
        .approvals
        .current()
        .ok_or(E::Closed)?;
    let opts = state
        .config
        .durable_approval
        .as_ref()
        .ok_or(E::Unsupported)?;
    if state.cancel.is_cancelled()
        || state.config.session_writer.get().is_none()
        || state.budget.check().is_some()
    {
        return Err(E::Closed);
    }
    if r.view(true, (opts.clock)()).stage != Stage::Revalidate {
        return Err(E::Expired);
    }
    state.log.append(K::ToolDispatched {
        tool_use_id: r.wait.call.clone(),
        tool_name: r.wait.tool.clone(),
        args_summary: r.wait.marker(),
    });
    write_locked(b, &mut state.log)
        .await
        .map_err(|_| E::Pending)
}
