//! Read-only inspection of one consistent prefix. No run or adapter required.
mod report;
pub use report::{Call, CallState, InspectionError, Outcome, Request, SessionInspection, Terminal};
#[cfg(test)]
mod tests;
mod usage;
pub use usage::{AttemptUsage, UsageReport};
mod snapshot;
pub use snapshot::{inspect_session, inspect_session_with, Observation, SessionReader, Snapshot};
mod description;
pub use description::{Comparison, ConfigurationDiff, ExecutionDescription, ExecutionFingerprint};
