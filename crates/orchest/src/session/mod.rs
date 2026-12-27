//! Session persistence: the append-only event log, its projection, and the
//! stores that hold it.

#[cfg(feature = "session-evidence")]
pub mod evidence;
pub mod inspection;
pub mod log;
#[cfg(feature = "sqlite-session")]
pub mod sqlite;
pub mod store;

pub use log::{
    summarize_args, DispatchRecord, SessionEvent, SessionEventKind, SessionLog, SessionProjection,
};
#[cfg(feature = "sqlite-session")]
pub use sqlite::SqliteSessionStore;
pub use store::{CheckpointPolicy, InMemorySessionStore, SessionError, SessionMeta, SessionStore};
pub mod approval;
pub mod input;
pub mod results;
pub use input::Address;
