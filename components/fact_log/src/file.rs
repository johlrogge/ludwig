use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use bus::{Fact, SessionId, Source, Value};
use stainless_facts::{FactStore, StoreError, StreamPosition};

use crate::{Log, LogError};

type Store = FactStore<SessionId, Value, Source>;

/// `facts.jsonl` in a directory. The log is locked for as long as this value lives,
/// so there is never a second writer.
pub struct FileLog {
    path: PathBuf,
    /// `None` after a failed write that could not be undone.
    store: Option<Store>,
    _lock: File,
}

impl FileLog {
    /// Open the log in `dir`; a missing directory is created, readable only by the user.
    pub fn open(dir: &Path) -> Result<Self, LogError> {
        let path = dir.join("facts.jsonl");
        let failed = |cause| LogError::Open {
            path: path.clone(),
            cause,
        };
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(failed)?;

        // A file of its own: stainless locks the log itself during every write. The
        // system releases the lock when the process ends, however it ends.
        let lock = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("daemon.lock"))
            .map_err(failed)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(LogError::InUse(path)),
            Err(TryLockError::Error(cause)) => return Err(failed(cause)),
        }

        cut_unfinished_line(&path).map_err(failed)?;
        let store = Store::open_or_create(&path).map_err(LogError::Write)?;
        Ok(Self {
            path,
            store: Some(store),
            _lock: lock,
        })
    }

    /// Cut the log back to `len` bytes, and reopen it so that stainless forgets the
    /// failed write too.
    fn undo_to(&mut self, len: u64) {
        self.store = truncate(&self.path, len)
            .map_err(StoreError::Io)
            .and_then(|()| Store::open_or_create(&self.path))
            .ok();
    }
}

impl Log for FileLog {
    fn read(&self) -> Result<Vec<Fact>, LogError> {
        let store = self.store.as_ref().ok_or(LogError::Broken)?;
        store
            .read_at(StreamPosition::START)
            .map_err(LogError::Write)?
            .zip(1..)
            .map(|(fact, line)| {
                fact.map_err(|cause| LogError::Read {
                    path: self.path.clone(),
                    line,
                    cause,
                })
            })
            .collect()
    }

    fn append(&mut self, facts: &[Fact]) -> Result<(), LogError> {
        let store = self.store.as_ref().ok_or(LogError::Broken)?;
        let before = length(&self.path).map_err(|e| LogError::Write(e.into()))?;
        store.append_batch(facts).map(drop).map_err(|error| {
            self.undo_to(before);
            LogError::Write(error)
        })
    }
}

fn length(path: &Path) -> io::Result<u64> {
    match path.metadata() {
        Ok(metadata) => Ok(metadata.len()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e),
    }
}

/// Leaves a file that is already short enough alone, a missing one included.
fn truncate(path: &Path, len: u64) -> io::Result<()> {
    if length(path)? <= len {
        return Ok(());
    }
    let file = OpenOptions::new().write(true).open(path)?;
    file.set_len(len)?;
    file.sync_all()
}

/// A crash during a write can leave part of a line at the end. Nobody was told that
/// write succeeded, and appending after it would make the line unreadable for good.
fn cut_unfinished_line(path: &Path) -> io::Result<()> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let complete = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    truncate(path, complete as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::status;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    fn append_raw(dir: &Path, bytes: &[u8]) {
        OpenOptions::new()
            .append(true)
            .open(dir.join("facts.jsonl"))
            .unwrap()
            .write_all(bytes)
            .unwrap();
    }

    #[test]
    fn a_new_directory_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("share/ludwig");
        FileLog::open(&dir).unwrap();
        let mode = dir.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn a_log_has_one_owner_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = FileLog::open(dir.path()).unwrap();
        assert!(matches!(FileLog::open(dir.path()), Err(LogError::InUse(_))));
        first.append(&status("still works")).unwrap();
        drop(first);
        assert_eq!(
            FileLog::open(dir.path()).unwrap().read().unwrap(),
            status("still works")
        );
    }

    #[test]
    fn a_line_cut_short_by_a_crash_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = FileLog::open(dir.path()).unwrap();
        log.append(&status("one")).unwrap();
        append_raw(dir.path(), br#"["session-a",{"t":"Sta"#);
        drop(log);

        let mut log = FileLog::open(dir.path()).unwrap();
        log.append(&status("two")).unwrap();
        drop(log);
        assert_eq!(
            FileLog::open(dir.path()).unwrap().read().unwrap(),
            [status("one"), status("two")].concat()
        );
    }

    #[test]
    fn an_unreadable_line_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = FileLog::open(dir.path()).unwrap();
        log.append(&status("one")).unwrap();
        append_raw(dir.path(), b"nonsense\n");
        assert!(matches!(log.read(), Err(LogError::Read { line: 3, .. })));
    }

    #[test]
    fn a_half_finished_write_is_undone() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = FileLog::open(dir.path()).unwrap();
        log.append(&status("one")).unwrap();
        let before = length(&log.path).unwrap();
        append_raw(dir.path(), b"[\"a whole line\"]\n[\"and half");
        log.undo_to(before);
        assert_eq!(log.read().unwrap(), status("one"));
        log.append(&status("two")).unwrap();
        assert_eq!(log.read().unwrap(), [status("one"), status("two")].concat());
    }

    #[test]
    fn a_log_that_could_not_be_undone_takes_no_more_writes() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = FileLog::open(dir.path()).unwrap();
        log.append(&status("one")).unwrap();
        // A directory in its place: neither writable nor truncatable.
        std::fs::remove_file(&log.path).unwrap();
        std::fs::create_dir(&log.path).unwrap();
        let mut append = || log.append(&status("two"));
        assert!(matches!(append(), Err(LogError::Write(_))));
        assert!(matches!(append(), Err(LogError::Broken)));
    }
}
