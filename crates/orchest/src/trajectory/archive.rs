use super::{Trajectory, TrajectoryError};
use std::{
    io::{ErrorKind, Read, Write},
    path::Path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveStatus {
    Created,
    Unchanged,
}

impl Trajectory {
    /// Publish to an existing private, host-controlled directory. Never overwrite.
    /// Same ID and exact bytes are idempotent. This is independent of Session flush.
    pub async fn archive(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<ArchiveStatus, TrajectoryError> {
        let document = self.clone();
        let directory = directory.as_ref().to_path_buf();
        tokio::task::spawn_blocking(move || {
            let path = directory.join(format!("{}.atif.jsonl", document.id()));
            let mut file = tempfile::NamedTempFile::new_in(&directory)?;
            file.write_all(document.as_jsonl().as_bytes())?;
            file.as_file().sync_all()?;
            match file.persist_noclobber(&path) {
                Ok(_) => Ok(ArchiveStatus::Created),
                Err(err) if err.error.kind() == ErrorKind::AlreadyExists => {
                    let meta = path.symlink_metadata()?;
                    if !meta.is_file() || meta.len() != document.as_jsonl().len() as u64 {
                        return Err(TrajectoryError::Conflict);
                    }
                    let mut existing = Vec::new();
                    // allow-blocking-io: the entire publication runs inside spawn_blocking.
                    std::fs::File::open(path)?
                        .take(meta.len() + 1)
                        .read_to_end(&mut existing)?;
                    if existing != document.as_jsonl().as_bytes() {
                        return Err(TrajectoryError::Conflict);
                    }
                    Ok(ArchiveStatus::Unchanged)
                }
                Err(err) => Err(err.error.into()),
            }
        })
        .await
        .map_err(std::io::Error::other)?
    }
}
