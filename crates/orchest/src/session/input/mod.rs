//! Durable user input. Authorize access to the store before exposing these operations.
mod identity;
pub use identity::{Address, InputError, Mode, Submission};
