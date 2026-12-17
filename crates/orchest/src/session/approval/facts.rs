use crate::{
    budget::BudgetUsage,
    run::RequestId,
    session::{input::Address, inspection::ExecutionFingerprint},
};
use serde::{Deserialize, Serialize};

/// Revision is the opening event sequence, independent of later observations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub address: Address,
    pub request: RequestId,
    pub revision: u64,
}

/// This variant always resumes at revalidation before attempt one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wait {
    pub key: Key,
    pub work: u64,
    pub launch: u64,
    pub step: u32,
    pub call: String,
    pub tool: String,
    pub attempt: u32,
    pub expires_ms: u64,
    pub execution: ExecutionFingerprint,
    pub reference: uuid::Uuid,
    pub digest: String,
    pub budget: BudgetUsage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Approve,
    Deny,
    Cancel,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub key: Key,
    pub action: Action,
    pub at_ms: u64,
    pub audit: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fact {
    AwaitFirst(Box<Wait>),
    Decision(Decision),
}
