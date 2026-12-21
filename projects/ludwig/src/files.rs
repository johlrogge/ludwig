use std::io::{self, Read};
use std::path::{Path, PathBuf};

use attachment::{File, LIMIT, Unfit};

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("{}: {cause}", .path.display())]
    Read { path: PathBuf, cause: io::Error },
    #[error(transparent)]
    Unfit(#[from] Unfit),
}

/// Read the files of one message, and no more of them than fits in one.
pub fn read_files(paths: &[PathBuf]) -> Result<Vec<File>, FileError> {
    let mut room = LIMIT;
    paths
        .iter()
        .map(|path| {
            let contents = read_up_to(path, room + 1).map_err(|cause| FileError::Read {
                path: path.clone(),
                cause,
            })?;
            room = room.checked_sub(contents.len()).ok_or(Unfit::TooLarge)?;
            Ok(File {
                name: path.to_string_lossy().into_owned(),
                contents,
            })
        })
        .collect()
}

fn read_up_to(path: &Path, len: usize) -> io::Result<Vec<u8>> {
    let mut contents = Vec::new();
    std::fs::File::open(path)?
        .take(len as u64)
        .read_to_end(&mut contents)?;
    Ok(contents)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_read_and_named_as_given() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("./a.md");
        std::fs::write(&path, "text").unwrap();
        let files = read_files(std::slice::from_ref(&path)).unwrap();
        assert_eq!(files[0].name, path.to_str().unwrap());
        assert_eq!(files[0].contents, b"text");
    }

    #[test]
    fn the_limit_is_for_all_files_together() {
        let dir = tempfile::tempdir().unwrap();
        let [half, one] = [("half", LIMIT / 2), ("one", 1)].map(|(name, len)| {
            let path = dir.path().join(name);
            std::fs::write(&path, vec![b'a'; len]).unwrap();
            path
        });
        assert_eq!(read_files(&[half.clone(), half.clone()]).unwrap().len(), 2);
        assert!(matches!(
            read_files(&[half.clone(), half, one]),
            Err(FileError::Unfit(Unfit::TooLarge))
        ));
    }

    #[test]
    fn an_unreadable_file_is_named() {
        let dir = tempfile::tempdir().unwrap();
        for path in [dir.path().join("missing.md"), dir.path().to_owned()] {
            let error = read_files(std::slice::from_ref(&path)).unwrap_err();
            let named = error.to_string();
            assert!(named.starts_with(path.to_str().unwrap()), "{named}");
        }
    }
}
