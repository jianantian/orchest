//! Durable user input. Authorize access to the store before exposing these operations.
mod identity;
pub use identity::{Address, InputError, Mode, Submission};
mod projection;
pub use projection::{Fact, Inputs, State, Status};
pub(crate) mod persistence;
pub use persistence::{request, Command, Receipt};
