//! Where the daemon keeps what is progress, not facts, across restarts: a file of its own
//! in its data directory for each, such as `drafts.json` for the operator's drafts.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use hub::{SetAside, Store};
use tempfile::NamedTempFile;

/// One file, replaced whole in one step, readable only by the user.
pub struct KeptFile(PathBuf);

impl KeptFile {
    /// The file `name` in `data_dir`, which exists.
    pub fn in_dir(data_dir: &Path, name: &str) -> Self {
        Self(data_dir.join(name))
    }

    fn name(&self) -> String {
        let name = self.0.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    fn dir(&self) -> &Path {
        self.0.parent().unwrap_or(Path::new("."))
    }
}

impl Store for KeptFile {
    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(&self.0) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(at_path(&self.0, e)),
        }
    }

    /// The file appears in one step, when it is complete; until then it has a name of its
    /// own and, as a `NamedTempFile`, mode 0600.
    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        let mut file = NamedTempFile::new_in(self.dir())?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist(&self.0)
            .map_err(|e| at_path(&self.0, e.error))?;
        File::open(self.dir())?.sync_all()
    }

    fn set_aside(&self, at: DateTime<Utc>) -> io::Result<SetAside> {
        let name = hub::unreadable_name(&self.name(), at);
        let aside = self.dir().join(&name);
        std::fs::rename(&self.0, &aside).map_err(|e| at_path(&self.0, e))?;
        // Moved: a directory that can't be synced only makes that less sure after a crash.
        let synced = File::open(self.dir()).and_then(|dir| dir.sync_all());
        Ok(SetAside {
            name: aside.display().to_string(),
            unsynced: synced.err(),
        })
    }
}

fn at_path(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn what_is_kept_is_read_back_from_a_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = KeptFile::in_dir(dir.path(), "drafts.json");
        assert_eq!(file.read().unwrap(), None);
        file.write(b"{\"1\":{}}").unwrap();
        file.write(b"{}").unwrap();
        assert_eq!(file.read().unwrap().as_deref(), Some(&b"{}"[..]));
        let path = dir.path().join("drafts.json");
        let mode = path.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

        let at = "2026-12-21T11:03:00Z".parse().unwrap();
        let aside = file.set_aside(at).unwrap();
        let expected = dir.path().join("drafts.json.unreadable-20261221T110300Z");
        assert_eq!(aside.name, expected.display().to_string());
        assert!(aside.unsynced.is_none());
        assert_eq!(std::fs::read(expected).unwrap(), b"{}");
        assert_eq!(file.read().unwrap(), None);
    }
}
