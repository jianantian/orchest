use crate::{model::ModelAdapter, run::AgentConfig, tool::registry::ToolRegistry};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Host-supplied stable identifiers. Never use credentials as identifiers.
/// Tool keys are registered names, values identify the implementation and revision.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExecutionDescription {
    pub model: Option<String>,
    pub window: Option<u64>,
    pub tools: Option<BTreeMap<String, Option<String>>>,
    pub authorization_domain: Option<String>,
    pub policy_revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionFingerprint {
    pub model: Option<String>,
    pub window: Option<u64>,
    pub tools: Option<BTreeMap<String, Option<String>>>,
    pub authorization_domain: Option<String>,
    pub policy_revision: Option<String>,
}
fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
fn field(s: Option<&str>) -> Option<String> {
    s.filter(|v| !v.trim().is_empty()).map(hash)
}
impl ExecutionDescription {
    pub fn fingerprint(&self) -> ExecutionFingerprint {
        ExecutionFingerprint {
            model: field(self.model.as_deref()),
            window: self.window,
            tools: self.tools.as_ref().map(|m| {
                m.iter()
                    .map(|(k, v)| (hash(k), field(v.as_deref())))
                    .collect()
            }),
            authorization_domain: field(self.authorization_domain.as_deref()),
            policy_revision: field(self.policy_revision.as_deref()),
        }
    }
    pub(crate) fn effective(
        config: &AgentConfig,
        model: &dyn ModelAdapter,
        registry: &ToolRegistry,
    ) -> ExecutionFingerprint {
        let mut d = config.execution_description.clone();
        d.model = Some(format!("{}/{}", model.provider_name(), model.model_name()));
        d.window = config
            .model
            .spec
            .context_window_size
            .or_else(|| model.capabilities().context_window_size);
        let versions = d.tools.take().unwrap_or_default();
        d.tools = Some(
            registry
                .list()
                .into_iter()
                .map(|t| {
                    let version = versions.get(&t.name).cloned().flatten();
                    (t.name, version)
                })
                .collect(),
        );
        let mut result = d.fingerprint();
        if config.context.is_some() {
            if let Some(rev) = &mut result.policy_revision {
                rev.insert_str(0, "context-v1:");
            }
        }
        result
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    #[default]
    NotCompared,
    Unknown,
    Same,
    Changed,
}
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigurationDiff {
    pub source_seq: Option<u64>,
    pub model: Comparison,
    pub window: Comparison,
    pub tools: Comparison,
    pub tool_versions: BTreeMap<String, Comparison>,
    pub authorization_domain: Comparison,
    pub policy_revision: Comparison,
}
fn compare<T: Eq>(a: Option<&T>, b: Option<&T>) -> Comparison {
    match (a, b) {
        (Some(x), Some(y)) if x == y => Comparison::Same,
        (Some(_), Some(_)) => Comparison::Changed,
        _ => Comparison::Unknown,
    }
}
impl ConfigurationDiff {
    pub(super) fn between(
        old: Option<&ExecutionFingerprint>,
        now: &ExecutionDescription,
        source_seq: Option<u64>,
    ) -> Self {
        let new = now.fingerprint();
        let previous = old
            .and_then(ExecutionFingerprint::context_policy)
            .map(str::to_owned);
        let mut d = Self {
            source_seq,
            model: compare(old.and_then(|o| o.model.as_ref()), new.model.as_ref()),
            window: compare(old.and_then(|o| o.window.as_ref()), new.window.as_ref()),
            authorization_domain: compare(
                old.and_then(|o| o.authorization_domain.as_ref()),
                new.authorization_domain.as_ref(),
            ),
            policy_revision: compare(previous.as_ref(), new.policy_revision.as_ref()),
            tools: Comparison::Unknown,
            tool_versions: BTreeMap::new(),
        };
        if let (Some(a), Some(b)) = (old.and_then(|o| o.tools.as_ref()), new.tools.as_ref()) {
            d.tools = Comparison::Same;
            for name in a.keys().chain(b.keys()) {
                let status = match (a.get(name), b.get(name)) {
                    (Some(x), Some(y)) => compare(x.as_ref(), y.as_ref()),
                    _ => Comparison::Changed,
                };
                d.tool_versions.insert(name.clone(), status);
                if status == Comparison::Changed
                    || (d.tools == Comparison::Same && status == Comparison::Unknown)
                {
                    d.tools = status;
                }
            }
        }
        d
    }
}

impl ExecutionFingerprint {
    // A tagged digest on ExecutionDescribed guards against silently resuming
    // a managed session without its policy. Approval facts stay unchanged.
    pub(crate) fn managed(&self) -> bool {
        self.policy_revision
            .as_deref()
            .is_some_and(|s| s.starts_with("context-v1:"))
    }
    pub(crate) fn context_policy(&self) -> Option<&str> {
        self.policy_revision
            .as_deref()
            .map(|s| s.strip_prefix("context-v1:").unwrap_or(s))
    }
    pub(crate) fn permits_reuse(&self, previous: &Self, tool: &str) -> bool {
        let id = hash(tool);
        let version = |d: &Self| d.tools.as_ref().and_then(|m| m.get(&id)).cloned().flatten();
        self.authorization_domain.is_some()
            && self.authorization_domain == previous.authorization_domain
            && self.policy_revision.is_some()
            && self.policy_revision == previous.policy_revision
            && version(self).is_some()
            && version(self) == version(previous)
    }
}
