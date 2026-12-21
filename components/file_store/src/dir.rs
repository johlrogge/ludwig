use std::fs::{DirBuilder, File};
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use attachment::ContentHash;
use tempfile::NamedTempFile;

use crate::{FileStoreError, Storage};

/// One file per hash in `files/`, readable only by the user.
pub struct DirStorage(PathBuf);

impl DirStorage {
    /// Open `files/` in `data_dir`; a missing directory is created.
    pub fn open(data_dir: &Path) -> Result<Self, FileStoreError> {
        let path = data_dir.join("files");
        let opened = DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&path)
            .and_then(|()| sync(data_dir));
        match opened {
            Ok(()) => Ok(Self(path)),
            Err(cause) => Err(FileStoreError::Open { path, cause }),
        }
    }
}

impl Storage for DirStorage {
    /// The file appears under its name in one step, when it is complete. Until then it
    /// has a name of its own and, as a `NamedTempFile`, mode 0600.
    fn write(&self, hash: &ContentHash, contents: &[u8]) -> io::Result<()> {
        let mut file = NamedTempFile::new_in(&self.0)?;
        file.write_all(contents)?;
        file.as_file().sync_all()?;
        file.persist(self.0.join(hash.to_string()))?;
        sync(&self.0)
    }

    fn read(&self, hash: &ContentHash) -> io::Result<Vec<u8>> {
        std::fs::read(self.0.join(hash.to_string()))
    }
}

/// Make the names in a directory safe against a crash.
fn sync(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn equal_contents_are_one_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let storage = DirStorage::open(dir.path()).unwrap();
        let hash = ContentHash::of(b"one");
        storage.write(&hash, b"one").unwrap();
        storage.write(&hash, b"one").unwrap();

        let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&storage.0), 0o700);
        let files: Vec<PathBuf> = std::fs::read_dir(&storage.0)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(files, [storage.0.join(hash.to_string())]);
        assert_eq!(mode(&files[0]), 0o600);
    }
}
