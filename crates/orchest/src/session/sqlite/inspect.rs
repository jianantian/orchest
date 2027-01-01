use super::{
    Arc, Connection, Digest, Mutex, OptionalExtension, SessionEvent, SessionMeta, Sha256,
    SqliteSessionStore,
};
#[cfg(unix)]
use super::{MetadataExt, ReaderFile};
use crate::session::inspection::{InspectionError as E, SessionReader, Snapshot};
use std::path::PathBuf;

fn io(e: std::io::Error) -> E {
    match e.kind() {
        std::io::ErrorKind::NotFound => E::StorageMissing,
        std::io::ErrorKind::PermissionDenied => E::PermissionDenied,
        _ => E::StorageError,
    }
}
fn db(e: rusqlite::Error) -> E {
    use rusqlite::ErrorCode::*;
    match e.sqlite_error_code() {
        Some(DatabaseBusy | DatabaseLocked | SchemaChanged) => E::ReadConflict,
        Some(PermissionDenied | ReadOnly | CannotOpen) => E::PermissionDenied,
        Some(SystemIoFailure | DiskFull) => E::StorageError,
        _ => E::CorruptLog,
    }
}

impl SqliteSessionStore {
    /// Open an existing database without migrations or a session writer.
    pub async fn open_reader(path: PathBuf) -> Result<Self, E> {
        tokio::task::spawn_blocking(move || {
            let path = path.canonicalize().map_err(io)?;
            let meta = path.metadata().map_err(io)?;
            if !meta.is_file() {
                return Err(E::StorageError);
            }
            #[cfg(unix)]
            let file = ReaderFile {
                path: path.clone(),
                device: meta.dev(),
                inode: meta.ino(),
            };
            let conn =
                Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .map_err(db)?;
            #[cfg(unix)]
            file.verify().map_err(|_| E::ReadConflict)?;
            Ok(Self {
                read_only: true,
                file_backed: true,
                conn: Arc::new(Mutex::new(conn)),
                #[cfg(unix)]
                reader_file: Some(Arc::new(file)),
            })
        })
        .await
        .map_err(|_| E::StorageError)?
    }
}

fn read(conn: &mut Connection, id: &str) -> Result<Snapshot, E> {
    let path = conn.path().filter(|p| !p.is_empty()).map(PathBuf::from);
    let scope = path
        .map(|path| -> Result<_, E> {
            let mut h = Sha256::new();
            #[cfg(unix)]
            {
                let m = path.metadata().map_err(io)?;
                h.update(m.dev().to_le_bytes());
                h.update(m.ino().to_le_bytes());
            }
            #[cfg(not(unix))]
            h.update(
                path.canonicalize()
                    .map_err(io)?
                    .as_os_str()
                    .as_encoded_bytes(),
            );
            Ok(format!("{:x}", h.finalize()))
        })
        .transpose()?;
    let tx = conn.transaction().map_err(db)?;
    let row: Option<(String, String)> = tx
        .query_row(
            "SELECT schema_version,meta_json FROM session_meta WHERE session_id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(db)?;
    let Some((schema, json)) = row else {
        let orphan: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM session_events WHERE session_id=?1)",
                [id],
                |r| r.get(0),
            )
            .map_err(db)?;
        return Err(if orphan {
            E::CorruptLog
        } else {
            E::SessionMissing
        });
    };
    if schema != SessionMeta::CURRENT_SCHEMA_VERSION {
        return Err(E::UnsupportedSchema);
    }
    let meta: SessionMeta = serde_json::from_str(&json).map_err(|_| E::CorruptLog)?;
    if meta.session_id != id || meta.schema_version != schema {
        return Err(E::CorruptLog);
    }
    let has_generations:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='session_instances')",[],|r|r.get(0)).map_err(db)?;
    let instance = if has_generations {
        tx.query_row(
            "SELECT instance FROM session_instances WHERE session_id=?1",
            [id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(db)?
        .map(|v| uuid::Uuid::parse_str(&v).map_err(|_| E::CorruptLog))
        .transpose()?
    } else {
        None
    };
    // Reserve once in this same snapshot. Growing a large event vector on the
    // blocking pool and dropping it on the caller can retain multiple buffers.
    // Count actual rows, never trust a possibly corrupt maximum sequence as a size.
    let count: i64 = tx
        .query_row(
            "SELECT count(*) FROM session_events WHERE session_id=?1",
            [id],
            |row| row.get(0),
        )
        .map_err(db)?;
    let mut events = Vec::new();
    events
        .try_reserve_exact(usize::try_from(count).map_err(|_| E::StorageError)?)
        .map_err(|_| E::StorageError)?;
    {
        let mut stmt = tx
            .prepare("SELECT seq,event_json FROM session_events WHERE session_id=?1 ORDER BY seq")
            .map_err(db)?;
        let mut rows = stmt.query([id]).map_err(db)?;
        while let Some(row) = rows.next().map_err(db)? {
            let seq =
                u64::try_from(row.get::<_, i64>(0).map_err(db)?).map_err(|_| E::CorruptLog)?;
            let raw = row
                .get_ref(1)
                .map_err(db)?
                .as_str()
                .map_err(|_| E::CorruptLog)?;
            let event: SessionEvent = serde_json::from_str(raw).map_err(|_| E::CorruptLog)?;
            if seq != event.seq || seq != events.len() as u64 + 1 {
                return Err(E::CorruptLog);
            }
            events.push(event);
        }
    }
    tx.commit().map_err(db)?;
    // A reader cannot establish the writer's historical synchronous settings.
    Ok(Snapshot {
        meta,
        events,
        identity: scope.zip(instance),
        durable_seq: None,
        attempts: vec![],
    })
}

#[async_trait::async_trait]
impl SessionReader for SqliteSessionStore {
    async fn snapshot(&self, id: &str) -> Result<Snapshot, E> {
        let conn = self.conn.clone();
        let id = id.to_owned();
        #[cfg(unix)]
        let file = self.reader_file.clone();
        tokio::task::spawn_blocking(move || {
            let mut conn = conn.lock().map_err(|_| E::StorageError)?;
            #[cfg(unix)]
            if let Some(f) = &file {
                f.verify().map_err(|_| E::ReadConflict)?;
            }
            let snapshot = read(&mut conn, &id)?;
            #[cfg(unix)]
            if let Some(f) = &file {
                f.verify().map_err(|_| E::ReadConflict)?;
            }
            Ok(snapshot)
        })
        .await
        .map_err(|_| E::StorageError)?
    }
}
