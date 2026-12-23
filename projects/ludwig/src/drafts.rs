//! Where the daemon keeps the operator's drafts: `drafts.json` in its data directory.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use hub::DraftStore;
use tempfile::NamedTempFile;

/// One file, replaced whole in one step, readable only by the user.
pub struct DraftFile(PathBuf);

impl DraftFile {
    /// `drafts.json` in `data_dir`, which exists.
    pub fn in_dir(data_dir: &Path) -> Self {
        Self(data_dir.join("drafts.json"))
    }

    fn dir(&self) -> &Path {
        self.0.parent().unwrap_or(Path::new("."))
    }
}

impl DraftStore for DraftFile {
    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(&self.0) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(at(&self.0, e)),
        }
    }

    /// The file appears in one step, when it is complete; until then it has a name of its
    /// own and, as a `NamedTempFile`, mode 0600.
    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        let mut file = NamedTempFile::new_in(self.dir())?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist(&self.0).map_err(|e| at(&self.0, e.error))?;
        File::open(self.dir())?.sync_all()
    }
}

fn at(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn what_is_kept_is_read_back_from_a_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = DraftFile::in_dir(dir.path());
        assert_eq!(file.read().unwrap(), None);
        file.write(b"{\"1\":{}}").unwrap();
        file.write(b"{}").unwrap();
        assert_eq!(file.read().unwrap().as_deref(), Some(&b"{}"[..]));
        let path = dir.path().join("drafts.json");
        let mode = path.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
