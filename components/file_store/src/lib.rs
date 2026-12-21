//! Where the contents of attached files are stored, by their hash. [`DirStorage`] and
//! [`MemoryStorage`] differ only in storage; [`FileStore`] checks what comes out.

mod dir;

use std::collections::HashMap;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use attachment::ContentHash;

pub use dir::DirStorage;

pub trait Storage: Send + Sync {
    /// Store the contents, replacing what is there under the same hash. They are safe
    /// against a crash when this returns.
    fn write(&self, hash: &ContentHash, contents: &[u8]) -> io::Result<()>;

    /// What is stored under the hash, unchecked; [`ErrorKind::NotFound`] if nothing is.
    fn read(&self, hash: &ContentHash) -> io::Result<Vec<u8>>;
}

#[derive(Debug, thiserror::Error)]
pub enum FileStoreError {
    #[error("cannot open the file store {}: {cause}", .path.display())]
    Open { path: PathBuf, cause: io::Error },
    #[error("cannot store a file: {0}")]
    Write(io::Error),
    #[error("the stored file {0} is missing")]
    Missing(ContentHash),
    #[error("the stored file {0} has been changed or damaged")]
    Damaged(ContentHash),
    #[error("cannot read the stored file {hash}: {cause}")]
    Read { hash: ContentHash, cause: io::Error },
}

pub struct FileStore(Box<dyn Storage>);

impl FileStore {
    pub fn new(storage: impl Storage + 'static) -> Self {
        Self(Box::new(storage))
    }

    /// Store contents under their hash. Equal contents are stored once.
    pub fn put(&self, hash: &ContentHash, contents: &[u8]) -> Result<(), FileStoreError> {
        self.0.write(hash, contents).map_err(FileStoreError::Write)
    }

    /// The contents with this hash, never any others.
    pub fn get(&self, hash: &ContentHash) -> Result<Vec<u8>, FileStoreError> {
        let contents = self.0.read(hash).map_err(|cause| match cause.kind() {
            ErrorKind::NotFound => FileStoreError::Missing(*hash),
            _ => FileStoreError::Read { hash: *hash, cause },
        })?;
        if ContentHash::of(&contents) != *hash {
            return Err(FileStoreError::Damaged(*hash));
        }
        Ok(contents)
    }
}

/// Lives as long as its clones do. Clones are the same storage, so a clone stands in
/// for reopening a directory.
#[derive(Debug, Clone, Default)]
pub struct MemoryStorage(Arc<Mutex<HashMap<ContentHash, Vec<u8>>>>);

impl Storage for MemoryStorage {
    fn write(&self, hash: &ContentHash, contents: &[u8]) -> io::Result<()> {
        let mut files = self.0.lock().expect("no panic while locked");
        files.insert(*hash, contents.to_vec());
        Ok(())
    }

    fn read(&self, hash: &ContentHash) -> io::Result<Vec<u8>> {
        let files = self.0.lock().expect("no panic while locked");
        files.get(hash).cloned().ok_or(ErrorKind::NotFound.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What every storage does; `open` opens the same one each time.
    fn contents_are_there_after_reopening<S: Storage + 'static>(open: impl Fn() -> S) {
        let (one, two) = (ContentHash::of(b"one"), ContentHash::of(b"two"));
        let files = FileStore::new(open());
        files.put(&one, b"one").unwrap();
        files.put(&one, b"one").unwrap();
        drop(files);

        let files = FileStore::new(open());
        assert_eq!(files.get(&one).unwrap(), b"one");
        assert!(matches!(files.get(&two), Err(FileStoreError::Missing(h)) if h == two));

        open().write(&two, b"not two").unwrap();
        assert!(matches!(files.get(&two), Err(FileStoreError::Damaged(h)) if h == two));
        files.put(&two, b"two").unwrap();
        assert_eq!(
            files.get(&two).unwrap(),
            b"two",
            "sending it again repairs it"
        );
    }

    #[test]
    fn memory_keeps_contents() {
        let storage = MemoryStorage::default();
        contents_are_there_after_reopening(|| storage.clone());
    }

    #[test]
    fn a_directory_keeps_contents() {
        let dir = tempfile::tempdir().unwrap();
        contents_are_there_after_reopening(|| DirStorage::open(dir.path()).unwrap());
    }
}
