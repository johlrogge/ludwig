use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use attachment::{File, LIMIT, Unfit};
use bus::text::is_unprintable;

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("{}: {cause}", .path.display())]
    Read { path: PathBuf, cause: io::Error },
    #[error("cannot save {}: {cause}", .path.display())]
    Write { path: PathBuf, cause: io::Error },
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

/// Save files that somebody else sent, and tell where they are. Each gets a directory of its
/// own in `dir`: two may have the same name.
pub fn save_files(files: &[File], dir: &Path) -> Result<Vec<PathBuf>, FileError> {
    (1..)
        .zip(files)
        .map(|(n, file)| {
            let dir = dir.join(format!("{n}"));
            let path = dir.join(own_name(&file.name));
            fs::create_dir(&dir)
                .and_then(|()| fs::write(&path, &file.contents))
                .map(|()| path.clone())
                .map_err(|cause| FileError::Write { path, cause })
        })
        .collect()
}

/// The last part of the path that the sender gave, so that it can't lead anywhere else or
/// break the line that it is printed in.
fn own_name(path: &str) -> String {
    let name = Path::new(path).file_name().unwrap_or_default();
    let name = name.to_string_lossy().replace(is_unprintable, "_");
    if name.is_empty() {
        return "file".to_owned();
    }
    name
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
    fn saved_files_stay_in_their_directory_whatever_they_are_called() {
        let root = tempfile::tempdir().unwrap();
        let names = [
            ("docs/view.ts", "1/view.ts"),
            ("view.ts", "2/view.ts"),
            ("../../etc/passwd", "3/passwd"),
            ("/etc/passwd", "4/passwd"),
            ("..", "5/file"),
            ("", "6/file"),
            ("a\nb\u{202e}", "7/a_b_"),
        ];
        let files = names.map(|(name, _)| File {
            name: name.into(),
            contents: name.into(),
        });
        let saved = save_files(&files, root.path()).unwrap();
        assert_eq!(saved, names.map(|(_, saved)| root.path().join(saved)));
        for (path, file) in saved.iter().zip(&files) {
            assert_eq!(fs::read(path).unwrap(), file.contents);
        }
        let again = save_files(&files, root.path()).unwrap_err().to_string();
        assert!(again.starts_with("cannot save "), "{again}");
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
