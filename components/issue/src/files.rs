//! Where the issue files come from: a directory on disk, or memory in tests. Both are read
//! and parsed the same way, by [`read`].

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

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

/// The files on disk.
#[derive(Debug, Clone, Copy, Default)]
pub struct DirFiles;

impl IssueFiles for DirFiles {
    fn files(&self, dir: &Path) -> io::Result<Option<Vec<Named>>> {
        let dir_name = short(dir);
        let entries = match std::fs::read_dir(dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            entries => entries.map_err(at(&dir_name))?,
        };
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry.map_err(at(&dir_name))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_issue(&name) {
                let path = format!("{dir_name}/{name}");
                let text = std::fs::read_to_string(entry.path()).map_err(at(&path))?;
                files.push((name, text));
            }
        }
        Ok(Some(files))
    }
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
}
