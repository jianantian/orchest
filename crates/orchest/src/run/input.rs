//! One serialization point shared by worker checkpoints and host commands.
//! Never hold this lock while calling tools, hooks or models.
use super::{actor::SessionBinding, RunHandle};
use crate::session::{
    input::{persistence, Address, Command, InputError as E, Receipt},
    SessionError, SessionLog,
};
use std::sync::{Arc, OnceLock, Weak};
use tokio::sync::{Mutex, Semaphore};

pub(crate) struct Gate {
    pub dirty: Mutex<bool>,
    slots: Semaphore,
}
impl Default for Gate {
    fn default() -> Self {
        Self {
            dirty: Mutex::new(false),
            slots: Semaphore::new(64),
        }
    }
}
type Lease = OnceLock<Arc<dyn Send + Sync>>;
pub(crate) struct Endpoint {
    pub binding: SessionBinding,
    pub writer: Weak<Lease>,
}

impl RunHandle {
    /// Uses the supervisor's lease even when the worker is blocked on a tool.
    pub async fn reliable_input(
        &self,
        address: Option<&Address>,
        command: Command,
    ) -> Result<Receipt, E> {
        let endpoint = self.endpoint.as_ref().ok_or(E::Unsupported)?;
        let b = &endpoint.binding;
        if !b.store.reliable_inputs() || b.store.guarded_reader().is_none() {
            return Err(E::Unsupported);
        }
        let writer = endpoint.writer.upgrade().ok_or(E::Closed)?;
        if writer.get().is_none() {
            return Err(E::Busy);
        }
        let _slot = b.gate.slots.try_acquire().map_err(|_| E::Busy)?;
        let mut dirty = b.gate.dirty.lock().await;
        if self.task_done.has_changed().is_err() {
            return Err(E::Closed);
        }
        // Set before awaiting storage: cancellation can race a committed append.
        if matches!(command, Command::Submit(_) | Command::Withdraw(_)) {
            *dirty = true
        }
        persistence::execute(&*b.store, &b.session_id, address, &command, true).await
    }
}

impl SessionBinding {
    pub(super) async fn sync_inputs(
        &self,
        log: &mut SessionLog,
        dirty: &mut bool,
    ) -> Result<(), SessionError> {
        if *dirty {
            let first = log.next_seq() - log.unpersisted().len() as u64;
            let events = self.store.read(&self.session_id, first).await?;
            log.merge_inputs(events)?;
            *dirty = false;
        }
        Ok(())
    }
}

pub(super) fn corrections(log: &SessionLog) -> Vec<String> {
    use crate::session::input::Mode;
    let inputs = &log.projection().inputs;
    inputs
        .work()
        .map(|work| inputs.queue(Mode::Correction { work }))
        .unwrap_or_default()
}
