//! Illustrative private, local test directory. One JSON document per database.
//! All mutations are a locked compare/replace. Never use a session ID as a path.
use async_trait::async_trait;
use fs2::FileExt;
use orchest::session::{
    inspection::{InspectionError, SessionReader, Snapshot},
    log::check_sequence,
    SessionError as Error, SessionEvent, SessionMeta, SessionStore,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    path::PathBuf,
    sync::Arc,
};
use tempfile::NamedTempFile;
use uuid::Uuid;

pub struct FileStore(pub PathBuf);

#[derive(Serialize, Deserialize)]
struct Row {
    instance: Uuid,
    meta: SessionMeta,
    events: Vec<SessionEvent>,
}
type Rows = BTreeMap<String, Row>;

fn storage(e: impl std::fmt::Display) -> Error {
    Error::Storage(e.to_string())
}

impl FileStore {
    // This lock lasts one transaction. The distinct writer lease below lasts
    // an entire run, including any flush, without blocking read-only inspection.
    async fn transaction<T: Send + 'static>(
        &self,
        write: bool,
        op: impl FnOnce(&mut Rows) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let root = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let lock = File::options()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(root.join("transaction"))
                .map_err(storage)?;
            FileExt::lock_exclusive(&lock).map_err(storage)?;
            let path = root.join("rows.json");
            let mut rows: Rows = match fs::read(&path) {
                Ok(bytes) => serde_json::from_slice(&bytes)?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Rows::new(),
                Err(e) => return Err(storage(e)),
            };
            let result = op(&mut rows)?;
            if write {
                let tmp = NamedTempFile::new_in(&root).map_err(storage)?;
                serde_json::to_writer(tmp.as_file(), &rows)?;
                tmp.as_file().sync_all().map_err(storage)?;
                tmp.persist(path).map_err(storage)?;
                #[cfg(unix)]
                File::open(root)
                    .and_then(|dir| dir.sync_all())
                    .map_err(storage)?;
            }
            Ok(result)
        })
        .await
        .map_err(storage)?
    }
}
#[async_trait]
impl SessionReader for FileStore {
    async fn snapshot(&self, id: &str) -> Result<Snapshot, InspectionError> {
        let id = id.to_owned();
        self.transaction(false, move |rows| Ok(rows.remove(&id)))
            .await
            .map_err(|_| InspectionError::StorageError)?
            .map(|row| Snapshot {
                meta: row.meta,
                identity: Some(("fixture".into(), row.instance)),
                durable_seq: Some(row.events.len() as u64),
                events: row.events,
                attempts: vec![],
            })
            .ok_or(InspectionError::SessionMissing)
    }
}
#[async_trait]
impl SessionStore for FileStore {
    fn guarded_reader(&self) -> Option<&dyn SessionReader> {
        Some(self)
    }
    fn reliable_inputs(&self) -> bool {
        true
    }

    async fn acquire_writer(&self, id: &str) -> Result<Option<Arc<dyn Send + Sync>>, Error> {
        let root = self.0.clone();
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || {
            // Hex is injective for the short IDs supported by this fixture.
            let name = id
                .as_bytes()
                .iter()
                .fold(String::from("writer-"), |mut buf, b| {
                    use std::fmt::Write;
                    let _ = write!(buf, "{b:02x}");
                    buf
                });
            let file = File::options()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(root.join(name))
                .map_err(storage)?;
            FileExt::try_lock_exclusive(&file).map_err(|e| match e.kind() {
                std::io::ErrorKind::WouldBlock => Error::WriterConflict(id),
                _ => storage(e),
            })?;
            Ok(Some(Arc::new(file) as Arc<dyn Send + Sync>))
        })
        .await
        .map_err(storage)?
    }
    async fn put_meta(&self, meta: &SessionMeta) -> Result<(), Error> {
        let meta = meta.clone();
        self.transaction(true, move |rows| {
            rows.entry(meta.session_id.clone())
                .and_modify(|row| row.meta = meta.clone())
                .or_insert_with(|| Row {
                    meta,
                    instance: Uuid::new_v4(),
                    events: vec![],
                });
            Ok(())
        })
        .await
    }
    async fn get_meta(&self, id: &str) -> Result<Option<SessionMeta>, Error> {
        let id = id.to_owned();
        self.transaction(false, move |rows| Ok(rows.get(&id).map(|r| r.meta.clone())))
            .await
    }
    async fn append(&self, id: &str, events: &[SessionEvent]) -> Result<(), Error> {
        let id = id.to_owned();
        let batch = events.to_vec();
        self.transaction(true, move |rows| {
            let row = rows.get_mut(&id).ok_or(Error::NotFound(id))?;
            check_sequence(row.events.len() as u64 + 1, &batch)?;
            row.events.extend(batch);
            Ok(())
        })
        .await
    }
    async fn read(&self, id: &str, from: u64) -> Result<Vec<SessionEvent>, Error> {
        let id = id.to_owned();
        self.transaction(false, move |rows| {
            Ok(rows
                .remove(&id)
                .into_iter()
                .flat_map(|r| r.events)
                .filter(|e| e.seq >= from)
                .collect())
        })
        .await
    }
    // Every successful mutation has already synced the replacement.
    async fn flush(&self, _: &str) -> Result<(), Error> {
        Ok(())
    }
    async fn list(&self) -> Result<Vec<String>, Error> {
        self.transaction(false, |rows| Ok(rows.keys().cloned().collect()))
            .await
    }
    async fn delete(&self, id: &str) -> Result<(), Error> {
        let _lease = self.acquire_writer(id).await?;
        let id = id.to_owned();
        self.transaction(true, move |rows| {
            rows.remove(&id);
            Ok(())
        })
        .await
    }
}
