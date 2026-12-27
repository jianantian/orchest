use crate::{atomic::CompletionRequest, model::ModelError, session::results::ResultReadError};
use serde_json::{json, Value};

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TrajectoryError {
    #[error("expected an opaque ASCII trajectory ID (1-64 letters, digits, _ or -)")]
    InvalidId,
    #[error("source unavailable: {0}")]
    Source(#[from] ResultReadError),
    #[error("cannot encode trajectory")]
    Encoding(#[from] serde_json::Error),
    #[error("archive already contains a different document for this ID")]
    Conflict,
    #[error("trajectory archive I/O failed")]
    Archive(#[from] std::io::Error),
}

/// One immutable, self-contained ATIF document. Can contain sensitive data.
/// Intentionally has no Debug representation. Use a new ID for a new cut.
#[derive(Clone)]
pub struct Trajectory {
    id: String,
    jsonl: std::sync::Arc<str>,
}

/// Text to include for an atomic call. All fields are withheld by default.
#[derive(Default)]
#[non_exhaustive]
pub struct CompletionDisclosure {
    pub system: bool,
    pub user: bool,
    pub response: bool,
}

const ATOMIC: &str = "org.orchest.atomic";

impl Trajectory {
    /// Record one call to atomic::complete from its matching request and result.
    /// This captures no transport attempts, raw errors, or application acceptance.
    pub fn completion(
        id: &str,
        request: &CompletionRequest,
        result: &Result<String, ModelError>,
        allow: &CompletionDisclosure,
    ) -> Result<Self, TrajectoryError> {
        validate_id(id)?;
        let mut steps = Vec::new();
        let mut add = |role: &str, text: &str, visible: bool| {
            let mut step = json!({"source": role});
            if visible {
                step["content"] = json!([{"type":"text","text":text}]);
            } else {
                step["extensions"] = json!({(ATOMIC): {"omitted":[[0,"content"]]}});
            }
            steps.push(step);
        };
        if let Some(text) = request.system.as_deref().filter(|s| !s.is_empty()) {
            add("system", text, allow.system);
        }
        add("user", &request.user, allow.user);
        let outcome = match result {
            Ok(text) => {
                add("agent", text, allow.response);
                "returned"
            }
            Err(_) => "failed",
        };
        Self::encode(
            id,
            json!({(ATOMIC):{"basis":"atomic","outcome":outcome}}),
            steps,
        )
    }

    /// Caller-supplied opaque identifier. Keep the mapping to private sources in the host.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// UTF-8, one meta record, one trajectory and zero or more steps. Store as one object.
    pub fn as_jsonl(&self) -> &str {
        &self.jsonl
    }

    pub(super) fn encode(
        id: &str,
        extensions: Value,
        steps: Vec<Value>,
    ) -> Result<Self, TrajectoryError> {
        let mut jsonl = String::new();
        let mut push = |mut row: Value| -> Result<(), serde_json::Error> {
            row.sort_all_objects();
            jsonl.push_str(&serde_json::to_string(&row)?);
            jsonl.push('\n');
            Ok(())
        };
        push(
            json!({"type":"meta","meta":{"schema_version":"ATIF-v2.0","document_type":"trajectories"}}),
        )?;
        let mut path =
            json!({"agent":{"name":"Orchest"},"step_count":steps.len(),"extensions":extensions});
        if !steps.is_empty() {
            path["first_step_id"] = json!(1);
        }
        push(json!({"type":"trajectory","trajectory_id":id,"trajectory":path}))?;
        for (index, mut step) in steps.into_iter().enumerate() {
            step["step_id"] = json!(index + 1);
            push(json!({"type":"step","trajectory_id":id,"step":step}))?;
        }
        Ok(Self {
            id: id.to_owned(),
            jsonl: jsonl.into(),
        })
    }
}

pub(super) fn validate_id(id: &str) -> Result<(), TrajectoryError> {
    if (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        Ok(())
    } else {
        Err(TrajectoryError::InvalidId)
    }
}
