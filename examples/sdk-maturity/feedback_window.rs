//! One bounded cohort, assigned by host admission time. IDs never cross the local join.
use super::feedback::{Feedback, Observation};
use serde_json::json;
use std::{collections::HashSet, io, path::Path, sync::Mutex};
use tempfile::NamedTempFile;

pub struct Window {
    feedback: Feedback,
    limit: usize,
    seen: Mutex<Seen>,
}

#[derive(Default)]
struct Seen {
    ids: HashSet<String>,
    duplicates: u64,
    overflow: bool,
}

impl Window {
    pub fn new(sdk: [u32; 3], synthetic: bool, limit: usize) -> Self {
        Self {
            feedback: Feedback::new(sdk, synthetic),
            limit,
            seen: Mutex::default(),
        }
    }

    /// A repeat, including a result reread, must not count as another start.
    pub fn begin(&self, id: &str) -> Option<Observation> {
        let mut seen = self.seen.lock().ok()?;
        if seen.ids.contains(id) {
            seen.duplicates += 1;
            return None;
        }
        if seen.ids.len() >= self.limit || id.is_empty() || id.len() > 256 {
            seen.overflow = true;
            return None;
        }
        seen.ids.insert(id.to_owned());
        Some(self.feedback.begin())
    }

    /// After draining the cohort, pass independent host rows (id, has model evidence).
    /// Run on a host maintenance worker. The first export owns this UTC slot.
    pub fn seal(
        self,
        inbox: &Path,
        end: u64,
        period: u64,
        registrations: impl IntoIterator<Item = (String, bool)>,
    ) -> io::Result<()> {
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        let seen = self.seen.into_inner().map_err(|_| invalid())?;
        let snapshot = self.feedback.snapshot();
        if seen.overflow
            || snapshot["active"] != 0
            || period == 0
            || end == 0
            || !end.is_multiple_of(period)
        {
            return Err(invalid());
        }
        let mut registered = HashSet::new();
        let (mut matched, mut with_model, mut matched_model) = (0u64, 0u64, 0u64);
        for (id, model) in registrations {
            let observed = seen.ids.contains(&id);
            if registered.len() >= self.limit
                || id.is_empty()
                || id.len() > 256
                || !registered.insert(id)
            {
                return Err(invalid());
            }
            matched += u64::from(observed);
            with_model += u64::from(model);
            matched_model += u64::from(observed && model);
        }
        let data = json!({
            "end": end, "period": period, "snapshot": snapshot,
            "registered": registered.len(), "matched": matched,
            "with_model": with_model, "matched_model": matched_model,
            "duplicates": seen.duplicates,
        });
        let directory = inbox.symlink_metadata()?;
        if !directory.is_dir() {
            return Err(invalid());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if directory.permissions().mode() & 0o077 != 0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        let enabled = || {
            inbox
                .join("enabled")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() == 0)
        };
        if !enabled() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut tmp = NamedTempFile::new_in(inbox)?;
        serde_json::to_writer(&mut tmp, &data)?;
        tmp.as_file().sync_all()?;
        if !enabled() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        tmp.persist_noclobber(inbox.join(format!("window-{end}.json")))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchest::run::RunOutcome;
    use serde_json::Value;

    fn inbox() -> tempfile::TempDir {
        let dir = tempfile::Builder::new()
            .permissions({
                use std::os::unix::fs::PermissionsExt;
                std::fs::Permissions::from_mode(0o700)
            })
            .tempdir()
            .unwrap();
        std::fs::write(dir.path().join("enabled"), []).unwrap();
        dir
    }

    #[test]
    fn equal_counts_do_not_prove_equal_coverage() {
        let dir = inbox();
        let batch = Window::new([0, 8, 0], true, 2);
        let run = batch.begin("private-a").unwrap();
        assert!(batch.begin("private-a").is_none());
        run.finish(
            Some(&RunOutcome::Aborted {
                reason: Some("private-error".into()),
                cancel_reason: None,
            }),
            None,
        );
        drop(batch.begin("private-b"));
        batch
            .seal(
                dir.path(),
                120,
                60,
                [("private-a".into(), false), ("private-c".into(), true)],
            )
            .unwrap();
        let text = std::fs::read_to_string(dir.path().join("window-120.json")).unwrap();
        assert!(!text.contains("private"));
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["registered"], 2);
        assert_eq!(value["snapshot"]["started"], 2);
        assert_eq!(value["matched"], 1);
        assert_eq!(value["with_model"], 1);
        assert_eq!(value["matched_model"], 0);
        assert_eq!(value["duplicates"], 1);
        assert_eq!(
            Window::new([0, 8, 0], true, 1)
                .seal(dir.path(), 120, 60, [])
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
    }

    #[test]
    fn refuse_inflight_overflow_duplicate_denominators_and_revocation() {
        let dir = inbox();
        let fresh = || Window::new([0, 8, 0], true, 2);
        let open = fresh();
        let active = open.begin("a").unwrap();
        assert!(open.seal(dir.path(), 60, 60, []).is_err());
        drop(active);
        let full = fresh();
        for id in ["a", "b", "c"] {
            drop(full.begin(id));
        }
        assert!(full.seal(dir.path(), 60, 60, []).is_err());
        assert!(fresh()
            .seal(
                dir.path(),
                60,
                60,
                [("a".into(), false), ("a".into(), false)]
            )
            .is_err());
        std::fs::remove_file(dir.path().join("enabled")).unwrap();
        assert!(fresh().seal(dir.path(), 60, 60, []).is_err());
        assert!(!dir.path().join("window-60.json").exists());
    }
}
