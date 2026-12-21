//! Where the issue files come from: a directory on disk, or memory in tests. Both are read
//! and parsed the same way, by [`read`].

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rustix::fs::{self, Mode, OFlags};

use crate::{Issue, parse_all};

/// The files of a directory of issues.
pub trait IssueFiles: Send + Sync {
    /// Every issue file in `dir`; `None` if there is no such directory. An error names
    /// what couldn't be read, relative to `dir`'s parent.
    fn files(&self, dir: &Path) -> io::Result<Option<Vec<Named>>>;
}

/// A file's name and its text.
pub type Named = (String, String);

/// What is known of a directory of issues.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shelf {
    NoDir,
    /// What can't be read or parsed, naming the file, such as `issues/0007-x.md: …`.
    Bad(String),
    /// Ordered by number, done ones included.
    Read(Vec<Issue>),
}

/// Read and parse the issues in `dir`.
pub fn read(files: &dyn IssueFiles, dir: &Path) -> Shelf {
    let files = match files.files(dir) {
        Ok(None) => return Shelf::NoDir,
        Ok(Some(files)) => files,
        Err(error) => return Shelf::Bad(error.to_string()),
    };
    let files = files.into_iter().filter(|(name, _)| is_issue(name));
    match parse_all(files) {
        Ok(issues) => Shelf::Read(issues),
        Err(error) => Shelf::Bad(format!("{}/{error}", short(dir))),
    }
}

/// Every Markdown file but the README.
fn is_issue(name: &str) -> bool {
    name.ends_with(".md") && name != "README.md"
}

/// The directory's own name, as the operator knows it within the repo.
fn short(dir: &Path) -> String {
    let name = dir.file_name().unwrap_or(dir.as_os_str());
    name.to_string_lossy().into_owned()
}

/// The files on disk. A session controls its repo, so nothing is followed: `issues` must
/// be a directory of its own, and each issue file a regular file in it, of at most
/// [`MOST`] bytes. Anything else refuses the whole directory, naming the file.
#[derive(Debug, Clone, Copy, Default)]
pub struct DirFiles;

/// The most bytes that an issue file may have.
pub const MOST: u64 = 64 * 1024;

impl IssueFiles for DirFiles {
    fn files(&self, dir: &Path) -> io::Result<Option<Vec<Named>>> {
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
            if is_issue(&name) {
                let path = format!("{dir_name}/{name}");
                let kind = entry.file_type().map_err(at(&path))?;
                if !kind.is_file() {
                    return Err(refused(&path, "not a regular file"));
                }
                let text = read_small(&held, &entry.file_name()).map_err(at(&path))?;
                files.push((name, text));
            }
        }
        Ok(Some(files))
    }
}

/// A regular file in the directory, never through a link, and never waiting for a writer.
fn read_small(dir: &OwnedFd, name: &std::ffi::OsStr) -> io::Result<String> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = std::fs::File::from(fs::openat(dir, name, flags, Mode::empty())?);
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.take(MOST + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MOST {
        let most = MOST / 1024;
        let error = format!("larger than {most} KiB");
        return Err(io::Error::new(io::ErrorKind::InvalidData, error));
    }
    String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// An error about what isn't read at all.
fn refused(name: &str, why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{name}: {why}"))
}

/// An error that names what it is about.
fn at(name: &str) -> impl Fn(io::Error) -> io::Error + '_ {
    move |e| io::Error::new(e.kind(), format!("{name}: {e}"))
}

/// Directories of files in memory, for tests. Clones share the same files.
#[derive(Debug, Clone, Default)]
pub struct MemoryFiles(Arc<Mutex<BTreeMap<PathBuf, Vec<Named>>>>);

impl MemoryFiles {
    /// The directory has these files now, and no others.
    pub fn put(&self, dir: impl Into<PathBuf>, files: &[(&str, &str)]) {
        let files = files
            .iter()
            .map(|(n, t)| ((*n).to_owned(), (*t).to_owned()));
        let mut dirs = self.0.lock().expect("a user of the files panicked");
        dirs.insert(dir.into(), files.collect());
    }
}

impl IssueFiles for MemoryFiles {
    fn files(&self, dir: &Path) -> io::Result<Option<Vec<Named>>> {
        let dirs = self.0.lock().expect("a user of the files panicked");
        Ok(dirs.get(dir).cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IssueNumber, Status};

    const OPEN: &str = "---\nstatus: open\n---\n\n# Hooks\n";

    #[test]
    fn a_directory_that_isnt_there_has_no_issues() {
        let files = MemoryFiles::default();
        assert_eq!(read(&files, Path::new("/projects/a/issues")), Shelf::NoDir);
    }

    #[test]
    fn a_bad_file_is_named_and_the_readme_is_skipped() {
        let files = MemoryFiles::default();
        let dir = Path::new("/projects/a/issues");
        let readme = ("README.md", "# Local issues\n");
        files.put(
            dir,
            &[readme, ("0007-screen.md", "---\nstatus: open\n---\n")],
        );
        let problem = "issues/0007-screen.md: missing the title".to_owned();
        assert_eq!(read(&files, dir), Shelf::Bad(problem));

        files.put(dir, &[readme, ("0003-hooks.md", OPEN), ("notes.txt", "")]);
        let Shelf::Read(issues) = read(&files, dir) else {
            panic!("not read");
        };
        assert_eq!(issues.len(), 1);
        let number: IssueNumber = "3".parse().unwrap();
        assert_eq!((issues[0].number, issues[0].status), (number, Status::Open));
    }

    #[test]
    fn the_files_on_disk_are_read_alike() {
        let repo = tempfile::tempdir().unwrap();
        let dir = repo.path().join("issues");
        assert_eq!(read(&DirFiles, &dir), Shelf::NoDir);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("README.md"), "# Local issues\n").unwrap();
        std::fs::write(dir.join("0003-hooks.md"), OPEN).unwrap();
        std::fs::write(dir.join("picture.png"), [0xff, 0xfe]).unwrap();
        let Shelf::Read(issues) = read(&DirFiles, &dir) else {
            panic!("not read");
        };
        assert_eq!(issues[0].title, "Hooks");
        std::fs::write(dir.join("0004-x.md"), [0xff, 0xfe]).unwrap();
        let Shelf::Bad(problem) = read(&DirFiles, &dir) else {
            panic!("read");
        };
        assert!(problem.starts_with("issues/0004-x.md: "), "{problem}");
    }

    /// A repo with an issues directory that has one good issue.
    fn repo() -> (tempfile::TempDir, PathBuf) {
        let repo = tempfile::tempdir().unwrap();
        let dir = repo.path().join("issues");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("0003-hooks.md"), OPEN).unwrap();
        (repo, dir)
    }

    #[test]
    fn a_link_to_a_file_outside_is_named_and_not_followed() {
        let (repo, dir) = repo();
        let outside = repo.path().join("secret.md");
        std::fs::write(&outside, OPEN).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("0004-x.md")).unwrap();
        let problem = "issues/0004-x.md: not a regular file".to_owned();
        assert_eq!(read(&DirFiles, &dir), Shelf::Bad(problem));
    }

    #[test]
    fn issues_that_is_a_link_is_not_followed() {
        let (repo, elsewhere) = repo();
        let dir = repo.path().join("linked");
        std::os::unix::fs::symlink(&elsewhere, &dir).unwrap();
        let problem = "linked: not a directory".to_owned();
        assert_eq!(read(&DirFiles, &dir), Shelf::Bad(problem));
    }

    #[test]
    fn a_fifo_is_named_and_never_waited_for() {
        let (_repo, dir) = repo();
        let mode = Mode::RUSR | Mode::WUSR;
        fs::mknodat(fs::CWD, dir.join("0004-x.md"), fs::FileType::Fifo, mode, 0).unwrap();
        let problem = "issues/0004-x.md: not a regular file".to_owned();
        assert_eq!(read(&DirFiles, &dir), Shelf::Bad(problem));
    }

    #[test]
    fn a_file_larger_than_64_kib_is_refused_by_name() {
        let (_repo, dir) = repo();
        let most = OPEN.to_owned() + &"x".repeat(usize::try_from(MOST).unwrap() - OPEN.len());
        std::fs::write(dir.join("0004-x.md"), &most).unwrap();
        let Shelf::Read(issues) = read(&DirFiles, &dir) else {
            panic!("not read");
        };
        assert_eq!(issues.len(), 2, "64 KiB is not too large");
        std::fs::write(dir.join("0004-x.md"), most + "x").unwrap();
        let problem = "issues/0004-x.md: larger than 64 KiB".to_owned();
        assert_eq!(read(&DirFiles, &dir), Shelf::Bad(problem));
    }
}
