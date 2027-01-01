use super::Resource;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// Trusted metadata supplied separately from model input and tool output.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextRead {
    pub tool: String,
    pub input: Value,
    pub resource: Resource,
    /// Lowercase SHA-256 of the complete UTF-8 text before any truncation.
    pub text_sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurrentValue {
    pub resource: Resource,
    pub text: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    pub previous: Resource,
    pub current: Resource,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextEvidence {
    /// Sequence of the matching committed ToolResult, scoped to this session.
    pub result_seq: u64,
    pub depends_on: Vec<Resource>,
    pub valid_until_ms: u64,
}

/// A current, authorized snapshot. Only a trusted host or read-only backend
/// should provide these facts. Never deserialize these from model output.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContextUpdate {
    pub reads: Vec<ContextRead>,
    pub current: Vec<Resource>,
    pub values: Vec<CurrentValue>,
    pub replacements: Vec<Replacement>,
    pub invalid_ranges: Vec<(Resource, Vec<String>)>,
    pub evidence: Vec<ContextEvidence>,
}

/// Optional read-only source for the current recipient. Implementations must
/// enforce read permissions and must not execute tools or cause side effects.
#[async_trait::async_trait]
pub trait ContextSource: Send + Sync {
    async fn snapshot(&self, requested: &[Resource]) -> Option<ContextUpdate>;
}

/// A grant covers this session and model only. Recreate after revocation.
/// The default grants nothing. No source is called unless explicitly supplied.
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContextConfig {
    pub allow_history: bool,
    pub allow_summary: bool,
    pub allow_fork: bool,
    pub required: Vec<Resource>,
    pub require_current: Vec<Resource>,
    pub facts: ContextUpdate,
    #[serde(skip)]
    pub source: Option<Arc<dyn ContextSource>>,
    #[serde(skip)]
    pub(in crate::run) revoked: Arc<AtomicBool>,
}
impl ContextConfig {
    /// Opt into request planning for an authorized history. Summary and
    /// delegation require separate grants.
    pub fn authorized() -> Self {
        Self {
            allow_history: true,
            ..Self::default()
        }
    }
    pub fn revoke(&self) {
        self.revoked.store(true, Ordering::Release);
    }
    pub(crate) fn granted(&self) -> bool {
        self.allow_history && !self.revoked.load(Ordering::Acquire)
    }
}
