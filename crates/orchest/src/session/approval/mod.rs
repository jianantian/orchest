//! First-dispatch approvals. Only trusted store readers may access raw facts.
mod facts;
mod projection;
pub use facts::{Action, Decision, Fact, Key, Wait};
pub use projection::{Approvals, Record};
mod report;
#[cfg(test)]
mod tests;
pub use report::{inspect, Clock, Report, Stage, View};
mod decision;
pub use decision::{decide, ApprovalError, Reply};
mod options;
pub use options::{system_clock, Options};
