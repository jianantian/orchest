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
