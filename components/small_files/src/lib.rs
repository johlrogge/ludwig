//! The small files of a directory in a repo that a session controls, read from outside:
//! nothing is followed, every file is capped in size, and nothing waits for a writer.

use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{self, Mode, OFlags};

/// A file's name and its text.
pub type Named = (String, String);

/// How much may be read of a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most files that it may keep.
    pub files: usize,
    /// The most bytes that each of them may have.
    pub bytes: u64,
}

/// The files in `dir` whose names `keep` accepts; `None` if there is no such directory.
/// `dir` must be a directory of its own, with at most `limits.files` such files, and each
/// a regular file in it, of at most `limits.bytes` bytes, in UTF-8. Anything else refuses
/// the whole directory, naming the file relative to `dir`'s parent, such as
/// `issues/0007-x.md: not a regular file`, or the directory when it has too many.
pub fn read_dir(
    dir: &Path,
    keep: impl Fn(&str) -> bool,
    limits: Limits,
) -> io::Result<Option<Vec<Named>>> {
    let dir_name = short(dir);
    match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(at(&dir_name)(e)),
        Ok(meta) if !meta.is_dir() => return Err(refused(&dir_name, "not a directory")),
        Ok(_) => {}
    }
    // Each file is opened in this directory, even if `dir` is replaced meanwhile.
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let opened = fs::openat(fs::CWD, dir, flags, Mode::empty());
    let held = opened.map_err(|e| at(&dir_name)(e.into()))?;
    let entries = std::fs::read_dir(dir).map_err(at(&dir_name))?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(at(&dir_name))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if keep(&name) {
            if files.len() == limits.files {
                let why = format!("more than {} files to read", limits.files);
                return Err(refused(&dir_name, &why));
            }
            let path = format!("{dir_name}/{name}");
            let kind = entry.file_type().map_err(at(&path))?;
            if !kind.is_file() {
                return Err(refused(&path, "not a regular file"));
            }
            let text = read_small(&held, &entry.file_name(), limits.bytes);
            let text = text.map_err(at(&path))?;
            files.push((name, text));
        }
    }
    files.sort();
    Ok(Some(files))
}

/// The directory's own name, as the operator knows it within the repo.
pub fn short(dir: &Path) -> String {
    let name = dir.file_name().unwrap_or(dir.as_os_str());
    name.to_string_lossy().into_owned()
}

/// A regular file in the directory, never through a link, and never waiting for a writer.
fn read_small(dir: &OwnedFd, name: &std::ffi::OsStr, most: u64) -> io::Result<String> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = std::fs::File::from(fs::openat(dir, name, flags, Mode::empty())?);
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.take(most + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        let error = format!("larger than {}", size(most));
        return Err(io::Error::new(io::ErrorKind::InvalidData, error));
    }
    String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// "64 KiB" for a whole number of KiB, else "1000 bytes": never rounded.
fn size(bytes: u64) -> String {
    if bytes.is_multiple_of(1024) {
        format!("{} KiB", bytes / 1024)
    } else {
        format!("{bytes} bytes")
    }
}

/// An error about what isn't read at all.
fn refused(name: &str, why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{name}: {why}"))
}

/// An error that names what it is about.
fn at(name: &str) -> impl Fn(io::Error) -> io::Error + '_ {
    move |e| io::Error::new(e.kind(), format!("{name}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(name: &str) -> bool {
        name.ends_with(".txt")
    }

    fn most(bytes: u64) -> Limits {
        Limits { files: 8, bytes }
    }

    #[test]
    fn only_the_kept_files_are_read_in_order_of_name() {
        let repo = tempfile::tempdir().unwrap();
        let dir = repo.path().join("notes");
        assert_eq!(read_dir(&dir, text, most(16)).unwrap(), None);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("b.txt"), "bee").unwrap();
        std::fs::write(dir.join("a.txt"), "ay").unwrap();
        std::fs::write(dir.join("c.png"), [0xff, 0xfe]).unwrap();
        let files = read_dir(&dir, text, most(16)).unwrap().unwrap();
        let want = [("a.txt", "ay"), ("b.txt", "bee")].map(|(n, t)| (n.into(), t.into()));
        assert_eq!(files, want);
    }

    #[test]
    fn a_file_larger_than_most_is_refused_by_name() {
        let repo = tempfile::tempdir().unwrap();
        let dir = repo.path().join("notes");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "x".repeat(2048)).unwrap();
        assert!(read_dir(&dir, text, most(2048)).is_ok());
        let error = read_dir(&dir, text, most(2047)).unwrap_err();
        assert_eq!(error.to_string(), "notes/a.txt: larger than 2047 bytes");
        let error = read_dir(&dir, text, most(1024)).unwrap_err();
        assert_eq!(error.to_string(), "notes/a.txt: larger than 1 KiB");
    }

    #[test]
    fn a_directory_with_too_many_files_is_refused() {
        let repo = tempfile::tempdir().unwrap();
        let dir = repo.path().join("notes");
        std::fs::create_dir(&dir).unwrap();
        for name in ["a.txt", "b.txt", "c.png", "d.png"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        let two = Limits {
            files: 2,
            bytes: 16,
        };
        assert_eq!(read_dir(&dir, text, two).unwrap().unwrap().len(), 2);
        std::fs::write(dir.join("c.txt"), "x").unwrap();
        let error = read_dir(&dir, text, two).unwrap_err();
        assert_eq!(error.to_string(), "notes: more than 2 files to read");
    }
}
