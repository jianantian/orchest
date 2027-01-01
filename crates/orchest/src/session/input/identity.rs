use crate::model::{ContentBlock, MediaSource, Role};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Stable within the authorized storage scope. Observation sequence is deliberately absent.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Address {
    pub scope: String,
    pub session_id: String,
    pub instance: uuid::Uuid,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Mode {
    Correction { work: u64 },
    FollowUp,
}

/// Version one stores all bytes inline. URLs alone have no immutable content identity.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Submission {
    pub id: String,
    pub role: Role,
    pub mode: Mode,
    pub content: Vec<ContentBlock>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum InputError {
    #[error("unsupported backend")]
    Unsupported,
    #[error("writer busy")]
    Busy,
    #[error("stale instance")]
    Stale,
    #[error("submission conflict")]
    Conflict,
    #[error("unknown submission or session")]
    Missing,
    #[error("invalid user input")]
    Invalid,
    #[error("target unavailable")]
    Closed,
    #[error("already included")]
    Included,
    #[error("invalid reliable input history")]
    Corrupt,
    #[error("storage unavailable")]
    Storage,
    #[error("durability unconfirmed")]
    Pending,
}

impl Submission {
    /// V1 hashes the typed wire form (fixed field order; ordered blocks, no text trimming).
    pub fn checksum(&self) -> Result<String, InputError> {
        if self.role != Role::User
            || self.id.trim().is_empty()
            || self.content.is_empty()
            || !self.content.iter().all(valid_block)
        {
            return Err(InputError::Invalid);
        }
        let bytes = serde_json::to_vec(&(1u8, self)).map_err(|_| InputError::Invalid)?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    /// Called after authorization and instance validation. Deduplicate before checking liveness.
    pub fn is_new(&self, known: Option<&Self>, active: Option<u64>) -> Result<bool, InputError> {
        if let Some(old) = known {
            return if self == old && self.checksum()? == old.checksum()? {
                Ok(false)
            } else {
                Err(InputError::Conflict)
            };
        }
        self.checksum()?;
        if let Mode::Correction { work } = self.mode {
            if Some(work) != active {
                return Err(InputError::Closed);
            }
        }
        Ok(true)
    }
}
fn valid_block(block: &ContentBlock) -> bool {
    let source = match block {
        ContentBlock::Text(_) => return true,
        ContentBlock::Image { source, .. } | ContentBlock::Audio { source } => source,
        ContentBlock::Video { source, fps, .. } if fps.is_none_or(f32::is_finite) => source,
        _ => return false,
    };
    matches!(source,MediaSource::Base64{media_type,data} if !media_type.is_empty()&&!data.is_empty())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attachment_identity_and_order() {
        let image = |data: &str| ContentBlock::Image {
            source: MediaSource::Base64 {
                media_type: "image/png".into(),
                data: data.into(),
            },
            detail: None,
        };
        let original = Submission {
            id: "photo".into(),
            role: Role::User,
            mode: Mode::FollowUp,
            content: vec![image("YQ=="), image("Yg==")],
        };
        let mut changed = original.clone();
        changed.content.reverse();
        assert_eq!(
            changed.is_new(Some(&original), None),
            Err(InputError::Conflict)
        );
        changed.content[0] = image("Yw==");
        assert_ne!(original.checksum(), changed.checksum());
        changed.content = vec![ContentBlock::MidConvSystem("injected".into())];
        assert_eq!(changed.checksum(), Err(InputError::Invalid));
        changed.content = vec![ContentBlock::Image {
            source: MediaSource::Url {
                url: "https://example.org".into(),
            },
            detail: None,
        }];
        assert_eq!(changed.checksum(), Err(InputError::Invalid));
    }
    #[test]
    fn retry_before_liveness() {
        let a = Submission {
            id: "a".into(),
            content: vec![ContentBlock::Text(" x".into())],
            role: Role::User,
            mode: Mode::Correction { work: 1 },
        };
        assert_eq!(a.is_new(None, None), Err(InputError::Closed));
        assert_eq!(a.is_new(Some(&a), None), Ok(false));
        let mut b = a.clone();
        b.content = vec![ContentBlock::Text("x".into())];
        assert_eq!(b.is_new(Some(&a), Some(1)), Err(InputError::Conflict));
        b = a.clone();
        b.role = Role::System;
        assert_eq!(b.is_new(Some(&a), None), Err(InputError::Conflict));
        assert_eq!(b.checksum(), Err(InputError::Invalid));
        b = a.clone();
        b.mode = Mode::Correction { work: 2 };
        assert_eq!(b.is_new(Some(&a), Some(2)), Err(InputError::Conflict));
    }
}
