//! SqliteSessionStore: file-backed session logs using SQLite.
//!
//! Metadata lives in `session_meta`; events live in `session_events` keyed by
//! `(session_id, seq)`, so a reader can resume from any sequence number.

use std::fs::{File, OpenOptions}; // allow-blocking-io: used by open_for_sdk's blocking worker.
use std::path::Path;
use std::sync::{Arc, Mutex};
#[cfg(unix)]
use std::{os::unix::fs::MetadataExt, path::PathBuf};

use async_trait::async_trait;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

mod inspect;
use super::log::{check_sequence, SessionEvent};
use super::store::{SessionError, SessionMeta, SessionStore};

pub struct SqliteSessionStore {
    read_only: bool,
    file_backed: bool,
    conn: Arc<Mutex<Connection>>,
    #[cfg(unix)]
    reader_file: Option<Arc<ReaderFile>>,
}

#[cfg(unix)]
struct ReaderFile {
    path: PathBuf,
    device: u64,
    inode: u64,
}

#[cfg(unix)]
impl ReaderFile {
    fn verify(&self) -> Result<(), SessionError> {
        // allow-blocking-io: evidence readers verify the path on the blocking pool.
        let metadata = std::fs::metadata(&self.path).map_err(storage)?;
        if (metadata.dev(), metadata.ino()) != (self.device, self.inode) {
            return Err(storage("the Session database file has been replaced"));
        }
        Ok(())
    }
}

/// An exclusive OS lock for one SDK session writer.
pub(crate) struct SqliteSessionWriter {
    lock: File,
    #[cfg(unix)]
    owner_pid: u32,
}

impl Drop for SqliteSessionWriter {
    fn drop(&mut self) {
        // After fork a child must not release the parent's shared flock.
        #[cfg(unix)]
        if self.owner_pid != std::process::id() {
            return;
        }
        // A concurrent spawn can hold a duplicate until exec, even with
        // CLOEXEC. End the lock with the last lease, not the last descriptor.
        if let Err(error) = fs2::FileExt::unlock(&self.lock) {
            tracing::warn!(%error, "session writer unlock failed, falling back to close");
        }
    }
}

fn storage(e: impl std::fmt::Display) -> SessionError {
    SessionError::Storage(e.to_string())
}

impl SqliteSessionStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, SessionError> {
        let conn = Connection::open(path).map_err(storage)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, SessionError> {
        let conn = Connection::open_in_memory().map_err(storage)?;
        Self::init(conn)
    }

    pub(crate) async fn open_for_sdk(
        path: std::path::PathBuf,
        session_id: String,
    ) -> Result<(Self, SqliteSessionWriter), SessionError> {
        tokio::task::spawn_blocking(move || {
            let connection = Connection::open(&path).map_err(storage)?;
            let canonical_path = path.canonicalize().map_err(storage)?;
            let writer = lock_session_writer(&canonical_path, &session_id)?;
            let store = Self::init(connection)?;
            Ok((store, writer))
        })
        .await
        .map_err(storage)?
    }

    /// Conditional resume must never initialize a missing or unrelated store.
    pub(crate) async fn open_existing_writer(
        path: std::path::PathBuf,
        session_id: String,
    ) -> Result<(Self, SqliteSessionWriter), SessionError> {
        tokio::task::spawn_blocking(move || {
            let path = path
                .canonicalize()
                .map_err(|_| SessionError::StaleObservation)?;
            let writer = lock_session_writer(&path, &session_id)?;
            #[cfg(unix)]
            let file = {
                let m = path.metadata().map_err(storage)?;
                ReaderFile {
                    path: path.clone(),
                    device: m.dev(),
                    inode: m.ino(),
                }
            };
            let conn =
                Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
                    .map_err(|_| SessionError::StaleObservation)?;
            Ok((
                Self {
                    read_only: false,
                    file_backed: true,
                    conn: Arc::new(Mutex::new(conn)),
                    #[cfg(unix)]
                    reader_file: Some(Arc::new(file)),
                },
                writer,
            ))
        })
        .await
        .map_err(storage)?
    }

    fn init(conn: Connection) -> Result<Self, SessionError> {
        // Evidence and Session databases must stay independent, even when two
        // hosts try to initialize the same empty file at the same time.
        #[cfg(feature = "session-evidence")]
        let mut conn = conn;
        #[cfg(feature = "session-evidence")]
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage)?;
        #[cfg(feature = "session-evidence")]
        let database = &tx;
        #[cfg(not(feature = "session-evidence"))]
        let database = &conn;
        #[cfg(feature = "session-evidence")]
        {
            let application_id: i32 = database
                .pragma_query_value(None, "application_id", |row| row.get(0))
                .map_err(storage)?;
            if application_id == crate::session::evidence::EVIDENCE_APPLICATION_ID {
                return Err(storage(
                    "the Session database must be separate from the evidence database",
                ));
            }
        }
        database
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS session_meta (
                session_id     TEXT PRIMARY KEY,
                schema_version TEXT NOT NULL,
                meta_json      TEXT NOT NULL,
                created_at     INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS session_instances (
                session_id TEXT PRIMARY KEY,
                instance TEXT NOT NULL UNIQUE
            );
            CREATE TRIGGER IF NOT EXISTS retire_session_instance
              AFTER DELETE ON session_meta BEGIN
                DELETE FROM session_instances WHERE session_id=OLD.session_id;
              END;
            CREATE TABLE IF NOT EXISTS session_events (
                session_id TEXT NOT NULL,
                seq        INTEGER NOT NULL,
                event_json TEXT NOT NULL,
                PRIMARY KEY (session_id, seq)
            );",
            )
            .map_err(storage)?;
        #[cfg(feature = "session-evidence")]
        tx.commit().map_err(storage)?;
        Ok(Self {
            read_only: false,
            file_backed: conn.path().is_some_and(|p| !p.is_empty()),
            conn: Arc::new(Mutex::new(conn)),
            #[cfg(unix)]
            reader_file: None,
        })
    }

    async fn with_conn<T, F>(&self, f: F) -> Result<T, SessionError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, SessionError> + Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        #[cfg(unix)]
        let reader_file = self.reader_file.clone();
        tokio::task::spawn_blocking(move || {
            let mut c = conn.lock().map_err(storage)?;
            #[cfg(unix)]
            if let Some(file) = &reader_file {
                file.verify()?;
            }
            f(&mut c)
        })
        .await
        .map_err(storage)?
    }
}

/// Use a separate OS lock per session. The database itself stays available
/// to other sessions while this lease is held. Keep the lock file in place
/// so concurrent readers never lock different inodes for the same session.
fn lock_session_writer(path: &Path, session_id: &str) -> Result<SqliteSessionWriter, SessionError> {
    let mut key = Sha256::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = path.metadata().map_err(storage)?;
        // Hard links can make SQLite clients use different journal files for
        // the same database. A canonical path handles symbolic links instead.
        if metadata.nlink() != 1 {
            return Err(storage("SDK SQLite databases require a single hard link"));
        }
        key.update(metadata.dev().to_le_bytes());
        key.update(metadata.ino().to_le_bytes());
    }
    #[cfg(not(unix))]
    key.update(path.as_os_str().as_encoded_bytes());
    key.update(session_id.as_bytes());
    let directory = path.with_file_name(".orchest-session-locks");
    // allow-blocking-io: the lock and path setup run in open_for_sdk's blocking worker.
    std::fs::create_dir_all(&directory).map_err(storage)?;
    let lock_path = directory.join(format!("{:x}.lock", key.finalize()));
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .map_err(storage)?;
    fs2::FileExt::try_lock_exclusive(&lock).map_err(|error| {
        if error.raw_os_error() == fs2::lock_contended_error().raw_os_error() {
            SessionError::WriterConflict(session_id.to_owned())
        } else {
            storage(error)
        }
    })?;
    Ok(SqliteSessionWriter {
        lock,
        #[cfg(unix)]
        owner_pid: std::process::id(),
    })
}

#[async_trait]
impl SessionStore for SqliteSessionStore {
    fn reliable_inputs(&self) -> bool {
        self.file_backed
    }
    async fn input_snapshot(
        &self,
        id: &str,
    ) -> Result<super::inspection::Snapshot, super::inspection::InspectionError> {
        // Each append commits an entire transaction. Separate readers never
        // see uncommitted rows; this is the process-crash guarantee of flush.
        let mut s = super::inspection::SessionReader::snapshot(self, id).await?;
        if self.file_backed {
            s.durable_seq = Some(s.events.len() as u64);
        }
        Ok(s)
    }
    fn writable(&self) -> bool {
        !self.read_only
    }
    fn guarded_reader(&self) -> Option<&dyn super::inspection::SessionReader> {
        (self.file_backed && !self.read_only).then_some(self)
    }
    async fn acquire_writer(&self, id: &str) -> Result<Option<Arc<dyn Send + Sync>>, SessionError> {
        let id = id.to_string();
        if self.read_only {
            return Err(SessionError::UnsupportedCondition);
        }
        let lease = self
            .with_conn(move |c| {
                let Some(path) = c.path().filter(|v| !v.is_empty()) else {
                    return Ok(None);
                };
                let path = Path::new(path).canonicalize().map_err(storage)?;
                lock_session_writer(&path, &id).map(Some)
            })
            .await?;
        Ok(lease.map(|l| Arc::new(l) as Arc<dyn Send + Sync>))
    }

    async fn put_meta(&self, meta: &SessionMeta) -> Result<(), SessionError> {
        let meta = meta.clone();
        self.with_conn(move |conn| {
            let c = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(storage)?;
            // Allocate only for fresh sessions. Neither reads nor metadata
            // updates manufacture a generation for a pre-existing legacy log.
            c.execute(
                "INSERT OR REPLACE INTO session_instances (session_id,instance)
                 SELECT ?1,?2 WHERE NOT EXISTS(SELECT 1 FROM session_meta WHERE session_id=?1)
                 AND NOT EXISTS(SELECT 1 FROM session_events WHERE session_id=?1)",
                params![meta.session_id,uuid::Uuid::new_v4().to_string()],
            ).map_err(storage)?;
            let json = serde_json::to_string(&meta)?;
            c.execute(
                "INSERT INTO session_meta (session_id, schema_version, meta_json, created_at)
                 VALUES (?1, ?2, ?3, ?4) ON CONFLICT(session_id) DO UPDATE SET
                 schema_version=excluded.schema_version,meta_json=excluded.meta_json,created_at=excluded.created_at",
                params![
                    meta.session_id,
                    meta.schema_version,
                    json,
                    meta.created_at_ms as i64
                ],
            )
            .map_err(storage)?;
            c.commit().map_err(storage)
        })
        .await
    }

    async fn get_meta(&self, session_id: &str) -> Result<Option<SessionMeta>, SessionError> {
        let id = session_id.to_string();
        let row: Option<(String, String)> = self
            .with_conn(move |c| {
                c.query_row(
                    "SELECT schema_version, meta_json FROM session_meta WHERE session_id = ?1",
                    params![id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(storage)
            })
            .await?;
        let Some((schema_version, json)) = row else {
            return Ok(None);
        };
        if schema_version != SessionMeta::CURRENT_SCHEMA_VERSION {
            return Err(SessionError::SchemaMismatch {
                expected: SessionMeta::CURRENT_SCHEMA_VERSION.into(),
                found: schema_version,
            });
        }
        let meta: SessionMeta = serde_json::from_str(&json)?;
        Ok(Some(meta))
    }

    async fn append(&self, session_id: &str, events: &[SessionEvent]) -> Result<(), SessionError> {
        let rows: Vec<(u64, String)> = events
            .iter()
            .map(|e| Ok((e.seq, serde_json::to_string(e)?)))
            .collect::<Result<_, serde_json::Error>>()?;
        let events = events.to_vec();
        let id = session_id.to_string();
        self.with_conn(move |c| {
            let tx = c.transaction().map_err(storage)?;
            let last: i64 = tx
                .query_row(
                    "SELECT COALESCE(MAX(seq), 0) FROM session_events WHERE session_id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .map_err(storage)?;
            check_sequence(u64::try_from(last).map_err(storage)? + 1, &events)?;
            {
                let mut stmt = tx
                    .prepare(
                        "INSERT INTO session_events (session_id, seq, event_json) \
                         VALUES (?1, ?2, ?3)",
                    )
                    .map_err(storage)?;
                for (seq, json) in rows {
                    stmt.execute(params![id, i64::try_from(seq).map_err(storage)?, json])
                        .map_err(storage)?;
                }
            }
            tx.commit().map_err(storage)?;
            Ok(())
        })
        .await
    }

    async fn read(
        &self,
        session_id: &str,
        from_seq: u64,
    ) -> Result<Vec<SessionEvent>, SessionError> {
        let id = session_id.to_string();
        // SQLite INTEGER is signed. A larger starting position is past every stored row.
        let Ok(from_seq) = i64::try_from(from_seq) else {
            return Ok(Vec::new());
        };
        let rows: Vec<String> = self
            .with_conn(move |c| {
                let mut stmt = c
                    .prepare(
                        "SELECT event_json FROM session_events \
                         WHERE session_id = ?1 AND seq >= ?2 ORDER BY seq",
                    )
                    .map_err(storage)?;
                let rows = stmt
                    .query_map(params![id, from_seq], |row| row.get(0))
                    .map_err(storage)?
                    .collect::<Result<Vec<String>, _>>()
                    .map_err(storage)?;
                Ok(rows)
            })
            .await?;
        rows.iter()
            .map(|json| serde_json::from_str(json).map_err(SessionError::from))
            .collect()
    }

    async fn read_event(
        &self,
        session_id: &str,
        seq: u64,
    ) -> Result<Option<SessionEvent>, SessionError> {
        let Ok(seq) = i64::try_from(seq) else {
            return Ok(None);
        };
        let id = session_id.to_owned();
        let payload: Option<String> = self
            .with_conn(move |conn| {
                conn.query_row(
                    "SELECT event_json FROM session_events WHERE session_id = ?1 AND seq = ?2",
                    params![id, seq],
                    |row| row.get(0),
                )
                .optional()
                .map_err(storage)
            })
            .await?;
        payload
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(SessionError::from)
    }

    /// Each `append` commits its own transaction, which SQLite makes durable
    /// at commit under its default `synchronous` setting, so there is nothing
    /// left to force here.
    async fn flush(&self, _session_id: &str) -> Result<(), SessionError> {
        Ok(())
    }

    async fn delete(&self, session_id: &str) -> Result<(), SessionError> {
        let _lease = self.acquire_writer(session_id).await?;
        let id = session_id.to_string();
        self.with_conn(move |c| {
            let tx = c.transaction().map_err(storage)?;
            tx.execute(
                "DELETE FROM session_meta WHERE session_id = ?1",
                params![id],
            )
            .map_err(storage)?;
            tx.execute(
                "DELETE FROM session_events WHERE session_id = ?1",
                params![id],
            )
            .map_err(storage)?;
            tx.commit().map_err(storage)?;
            Ok(())
        })
        .await
    }

    async fn list(&self) -> Result<Vec<String>, SessionError> {
        self.with_conn(|c| {
            let mut stmt = c
                .prepare(
                    "SELECT session_id FROM session_meta \
                     UNION SELECT DISTINCT session_id FROM session_events",
                )
                .map_err(storage)?;
            let ids = stmt
                .query_map([], |row| row.get(0))
                .map_err(storage)?
                .collect::<Result<Vec<String>, _>>()
                .map_err(storage)?;
            Ok(ids)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ContentBlock, MediaSource, Message, Role};
    use crate::session::log::{SessionEventKind, SessionProjection};

    #[cfg(unix)]
    #[test]
    fn writer_handoff_ignores_duplicate_descriptors_but_respects_live_leases() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.db");
        File::create(&path).unwrap();
        let acquire = || lock_session_writer(&path, "s");
        let lease = Arc::new(acquire().unwrap());
        let last = Arc::clone(&lease);
        // Like the descriptor held between fork and exec, this shares the
        // open file description but is not an owner of the Rust lease.
        let inherited = lease.lock.try_clone().unwrap();
        // Dropping a forked copy must not unlock the live owner's lease.
        drop(SqliteSessionWriter {
            lock: inherited.try_clone().unwrap(),
            owner_pid: lease.owner_pid.wrapping_add(1),
        });
        drop(lease);
        assert!(matches!(acquire(), Err(SessionError::WriterConflict(_))));
        drop(last);

        let next = acquire().unwrap();
        drop(inherited);
        assert!(matches!(acquire(), Err(SessionError::WriterConflict(_))));
        drop(next);
        assert!(acquire().is_ok());
    }

    fn user_event(seq: u64, text: &str) -> SessionEvent {
        SessionEvent {
            seq,
            timestamp_ms: 0,
            kind: SessionEventKind::UserMessage {
                content: vec![ContentBlock::Text(text.into())],
            },
        }
    }

    #[tokio::test]
    async fn sqlite_append_and_read_roundtrip() {
        let store = SqliteSessionStore::open_in_memory().unwrap();
        store
            .append("s", &[user_event(1, "a"), user_event(2, "b")])
            .await
            .unwrap();
        store.flush("s").await.unwrap();
        let events = store.read("s", 1).await.unwrap();
        assert_eq!(events, vec![user_event(1, "a"), user_event(2, "b")]);
        assert_eq!(
            store.read_event("s", 2).await.unwrap(),
            Some(user_event(2, "b"))
        );
        assert_eq!(store.read_event("s", 3).await.unwrap(), None);
    }

    #[tokio::test]
    async fn sqlite_incremental_read_by_seq() {
        let store = SqliteSessionStore::open_in_memory().unwrap();
        for seq in 1..=5 {
            store
                .append("s", &[user_event(seq, &seq.to_string())])
                .await
                .unwrap();
        }
        let tail = store.read("s", 4).await.unwrap();
        assert_eq!(tail.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![4, 5]);
    }

    #[tokio::test]
    async fn sqlite_append_rejects_sequence_conflict_atomically() {
        let store = SqliteSessionStore::open_in_memory().unwrap();
        store.append("s", &[user_event(1, "a")]).await.unwrap();
        let err = store
            .append("s", &[user_event(2, "b"), user_event(4, "c")])
            .await
            .unwrap_err();
        assert!(matches!(err, SessionError::SequenceConflict { .. }));
        assert_eq!(store.read("s", 1).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn sqlite_roundtrip_preserves_image_content_block() {
        let store = SqliteSessionStore::open_in_memory().unwrap();
        let content = vec![
            ContentBlock::Text("describe this".to_string()),
            ContentBlock::Image {
                source: MediaSource::Url {
                    url: "https://example.com/cat.png".to_string(),
                },
                detail: None,
            },
        ];
        let event = SessionEvent {
            seq: 1,
            timestamp_ms: 0,
            kind: SessionEventKind::UserMessage {
                content: content.clone(),
            },
        };
        store.append("img", &[event]).await.unwrap();
        let projection = SessionProjection::from_events(&store.read("img", 1).await.unwrap());
        assert_eq!(
            projection.messages,
            vec![Message {
                role: Role::User,
                content
            }]
        );
    }

    #[tokio::test]
    async fn sqlite_meta_roundtrip_and_schema_mismatch() {
        let store = SqliteSessionStore::open_in_memory().unwrap();
        store
            .put_meta(&SessionMeta::new("s", "agent"))
            .await
            .unwrap();
        assert_eq!(
            store.get_meta("s").await.unwrap().unwrap().agent_name,
            "agent"
        );
        assert!(store.read("s", 1).await.unwrap().is_empty());
        {
            let c = store.conn.lock().unwrap();
            c.execute(
                "UPDATE session_meta SET schema_version = '0.1' WHERE session_id = 's'",
                [],
            )
            .unwrap();
        }
        assert!(matches!(
            store.get_meta("s").await,
            Err(SessionError::SchemaMismatch { .. })
        ));
    }

    #[tokio::test]
    async fn sqlite_delete_and_list() {
        let store = SqliteSessionStore::open_in_memory().unwrap();
        for id in ["a", "b", "c"] {
            store
                .put_meta(&SessionMeta::new(id, "agent"))
                .await
                .unwrap();
            store.append(id, &[user_event(1, id)]).await.unwrap();
        }
        let mut ids = store.list().await.unwrap();
        ids.sort();
        assert_eq!(ids, vec!["a", "b", "c"]);
        store.delete("b").await.unwrap();
        assert!(store.get_meta("b").await.unwrap().is_none());
        assert!(store.read("b", 1).await.unwrap().is_empty());
        store.delete("nonexistent").await.unwrap();
    }

    #[cfg(feature = "session-evidence")]
    #[tokio::test]
    async fn sqlite_concurrent_sdk_writers_can_initialize_a_new_database() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("sessions.sqlite");
        let (first, second) = tokio::join!(
            SqliteSessionStore::open_for_sdk(database.clone(), "first".into()),
            SqliteSessionStore::open_for_sdk(database, "second".into()),
        );
        assert!(first.is_ok(), "{:?}", first.err());
        assert!(second.is_ok(), "{:?}", second.err());
    }

    #[tokio::test]
    async fn sqlite_concurrent_appends_to_distinct_sessions() {
        let store = Arc::new(SqliteSessionStore::open_in_memory().unwrap());
        let handles: Vec<_> = (0..10)
            .map(|i| {
                let s = Arc::clone(&store);
                tokio::spawn(async move {
                    let id = format!("concurrent-{i}");
                    s.append(&id, &[user_event(1, "x")]).await.unwrap();
                })
            })
            .collect();
        for h in handles {
            h.await.unwrap();
        }
        assert_eq!(store.list().await.unwrap().len(), 10);
    }
}
