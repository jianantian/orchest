//! Commands for a live conversation. A Session input has a separate, durable identity.
use super::{actor::AgentMsg, RunHandle};
use ractor::{ActorRef, ActorStatus};
use tokio::sync::oneshot;

/// A transient command for the current worker. Use
/// [`RunHandle::reliable_input`] for deduplication, withdrawal and recovery.
#[derive(Debug)]
#[non_exhaustive]
pub enum LiveInput {
    /// An ordinary user message.
    Message(String),
    /// A trusted host instruction. Never promote untrusted user text to this role.
    Steer(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RunControlError {
    #[error("the run was cancelled")]
    Cancelled,
    #[error("the worker is no longer available")]
    Closed,
    #[error("the worker ended without confirming input acceptance")]
    Unconfirmed,
}

/// Proof of queuing only. Dropping this ticket does not withdraw the command.
#[derive(Debug)]
#[must_use = "await accepted() for live acceptance, or explicitly discard the ticket"]
pub struct InputTicket(oneshot::Receiver<()>);

impl InputTicket {
    /// Resolves after the worker adds this command to its in-memory conversation
    /// between steps. This does not imply a model read or a durable checkpoint.
    /// Keep draining the primary stream while waiting, including approval requests.
    pub async fn accepted(self) -> Result<(), RunControlError> {
        self.0.await.map_err(|_| RunControlError::Unconfirmed)
    }
}

impl RunHandle {
    /// Wait for the command endpoint without subscribing. A snapshot only:
    /// the run can end immediately afterwards. Drain events concurrently when
    /// startup hooks can block on backpressure. Cancellation interrupts the wait.
    pub async fn ready(&self) -> Result<(), RunControlError> {
        self.worker().await.map(drop)
    }

    async fn worker(&self) -> Result<ActorRef<AgentMsg>, RunControlError> {
        loop {
            let notified = self.ready.notified();
            if self.cancel.is_cancelled() {
                return Err(RunControlError::Cancelled);
            }
            if self.task_done.has_changed().is_err() {
                return Err(RunControlError::Closed);
            }
            let current = self
                .actor_ref
                .lock()
                .map_err(|_| RunControlError::Closed)?
                .clone();
            if let Some(worker) = current {
                return match worker.get_status() {
                    ActorStatus::Starting | ActorStatus::Running | ActorStatus::Upgrading => {
                        Ok(worker)
                    }
                    _ => Err(RunControlError::Closed),
                };
            }
            tokio::select! {
                _ = self.cancel.cancelled() => return Err(RunControlError::Cancelled),
                _ = self.wait_for_task() => return Err(RunControlError::Closed),
                _ = notified => {}
            }
        }
    }

    /// Wait for readiness and enqueue once. A ticket does not block on the
    /// current step. Do not automatically replay unconfirmed input on restart.
    pub async fn submit_live(&self, input: LiveInput) -> Result<InputTicket, RunControlError> {
        let worker = self.worker().await?;
        let (tx, rx) = oneshot::channel();
        worker
            .cast(AgentMsg::Input(input, Some(tx)))
            .map_err(|_| RunControlError::Closed)?;
        Ok(InputTicket(rx))
    }
}
