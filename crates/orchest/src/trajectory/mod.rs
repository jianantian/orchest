//! Opt-in, portable ATIF v2.0 trajectories. Authorize the source, disclosure and
//! destination separately. These documents never grant replay or execution rights.
mod archive;
mod document;
mod session;

pub use archive::ArchiveStatus;
pub use document::{CompletionDisclosure, Trajectory, TrajectoryError};
pub use session::Disclosure;
