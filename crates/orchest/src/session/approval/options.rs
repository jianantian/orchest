use super::{ApprovalError as E, Clock};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

/// The host provisions a private durable directory shared by authorized
/// workers and retains files until the corresponding waits are settled.
#[derive(Clone)]
pub struct Options {
    pub directory: PathBuf,
    pub ttl_ms: u64,
    pub clock: Clock,
}
pub fn system_clock() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}
pub(crate) fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
impl Options {
    pub fn new(directory: PathBuf, ttl_ms: u64) -> Self {
        Self {
            directory,
            ttl_ms,
            clock: system_clock,
        }
    }
    pub(crate) async fn save(&self, value: &Value) -> Result<(Uuid, String), E> {
        let path = self.directory.clone();
        let bytes = serde_json::to_vec(value).map_err(|_| E::Arguments)?;
        tokio::task::spawn_blocking(move || {
            // allow-blocking-io: dedicated blocking task; sync the directory entry before publishing the wait.
            use std::{
                fs::{File, OpenOptions},
                io::Write,
            };
            let reference = Uuid::new_v4();
            let mut opts = OpenOptions::new();
            opts.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut file = opts
                .open(path.join(reference.to_string()))
                .map_err(|_| E::Arguments)?;
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| E::Arguments)?;
            File::open(path)
                .and_then(|f| f.sync_all())
                .map_err(|_| E::Arguments)?;
            Ok((reference, digest(&bytes)))
        })
        .await
        .map_err(|_| E::Arguments)?
    }
}
impl Options {
    pub(crate) async fn read(&self, wait: &super::Wait) -> Result<Value, E> {
        let bytes = tokio::fs::read(self.directory.join(wait.reference.to_string()))
            .await
            .map_err(|_| E::Arguments)?;
        if digest(&bytes) != wait.digest {
            return Err(E::Arguments);
        }
        serde_json::from_slice(&bytes).map_err(|_| E::Arguments)
    }
}
