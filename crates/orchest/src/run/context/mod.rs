//! Opt-in, per-attempt context assembly. The execution log is never rewritten
//! by deterministic planning. See the context management guide.
mod facts;
mod plan;
mod policy;
mod runtime;
#[cfg(test)]
mod tests;
pub use facts::Resource;
pub use policy::{
    ContextConfig, ContextEvidence, ContextRead, ContextSource, ContextUpdate, CurrentValue,
    Replacement,
};
pub(crate) use runtime::{check_history, prepare, Validity};
