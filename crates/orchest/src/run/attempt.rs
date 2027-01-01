//! A correlation point for host model adapters, independent of evidence storage.

use super::RunId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Why the runtime is invoking the model.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AttemptPurpose {
    /// Generate the next assistant turn.
    AgentStep,
    /// Summarize history for context compaction.
    CompactionSummary,
}

/// Metadata for one invocation of a run's model adapter.
///
/// A host can record this alongside its own call ID before admission. An attempt
/// can be rejected locally, cancelled or perform multiple transport operations.
/// Never use the attempt ID as an idempotency key for a business operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModelAttempt {
    /// Fresh for each attempt. Matches the optional Session evidence ID.
    pub attempt_id: Uuid,
    /// Run making this call, which can be a child run.
    pub run_id: RunId,
    /// Step within that run. A step can span multiple attempts.
    pub step: u32,
    /// Zero-based retry index for this model phase. Summaries use zero.
    pub ordinal: u32,
    /// Distinguishes an ordinary step from a compaction summary.
    pub purpose: AttemptPurpose,
}

tokio::task_local! {
    static CURRENT: ModelAttempt;
}

impl ModelAttempt {
    /// Return the innermost run attempt while its adapter future is polled.
    ///
    /// Inline delegates share the scope across awaits. Separately spawned
    /// tasks do not inherit it. Copy the value before spawning if necessary.
    /// Outside such a call (including standalone model use), returns `None`.
    pub fn current() -> Option<Self> {
        CURRENT.try_with(|attempt| *attempt).ok()
    }

    pub(crate) fn new(run_id: RunId, step: u32, ordinal: u32, purpose: AttemptPurpose) -> Self {
        Self {
            attempt_id: Uuid::new_v4(),
            run_id,
            step,
            ordinal,
            purpose,
        }
    }

    pub(super) async fn scope<T>(self, future: impl std::future::Future<Output = T>) -> T {
        CURRENT.scope(self, future).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn nested_scopes_restore_the_outer_attempt_and_do_not_leak_to_spawn() {
        let outer = ModelAttempt::new(RunId::new(), 1, 0, AttemptPurpose::AgentStep);
        let inner = ModelAttempt::new(RunId::new(), 1, 0, AttemptPurpose::CompactionSummary);
        assert_eq!(ModelAttempt::current(), None);
        outer
            .scope(async {
                assert_eq!(ModelAttempt::current(), Some(outer));
                inner
                    .scope(async {
                        tokio::task::yield_now().await;
                        assert_eq!(ModelAttempt::current(), Some(inner));
                        assert_eq!(
                            tokio::spawn(async { ModelAttempt::current() })
                                .await
                                .unwrap(),
                            None
                        );
                    })
                    .await;
                assert_eq!(ModelAttempt::current(), Some(outer));
            })
            .await;
        assert_eq!(ModelAttempt::current(), None);
    }
}
