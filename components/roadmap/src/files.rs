//! Where a roadmap comes from: a repo's root on disk, or memory in tests. Both are read and
//! parsed the same way, by [`read`].

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::{Plan, parse};

/// The roadmap's file name, at a repo's root.
pub const FILE: &str = "ROADMAP.md";

/// The roadmaps of repos.
pub trait RoadmapFiles: Send + Sync {
    /// The text of `ROADMAP.md` in `repo`; `None` if there is none. An error names what
    /// couldn't be read.
    fn file(&self, repo: &Path) -> io::Result<Option<String>>;
}

/// Read and parse the roadmap of the repo in `repo`.
pub fn read(files: &dyn RoadmapFiles, repo: &Path) -> Plan {
    match files.file(repo) {
        Ok(None) => Plan::NoFile,
        Err(error) => Plan::Bad(error.to_string()),
        Ok(Some(text)) => match parse(&text) {
            Ok(sections) => Plan::Read(sections),
            Err(problem) => Plan::Bad(format!("{FILE}: {problem}")),
        },
    }
}

/// The file on disk. A session controls its repo, so nothing is followed: it must be a
/// regular file at the repo's root, of at most [`MOST`] bytes. Anything else refuses it,
/// naming it.
#[derive(Debug, Clone, Copy, Default)]
pub struct DirFiles;

/// The most bytes that a roadmap may have.
pub const MOST: u64 = 64 * 1024;

impl RoadmapFiles for DirFiles {
    fn file(&self, repo: &Path) -> io::Result<Option<String>> {
        let limits = small_files::Limits {
            files: 1,
            bytes: MOST,
        };
        let read = small_files::read_dir(repo, |name| name == FILE, limits);
        // The errors name the file within the repo, as the operator knows it.
        let within = format!("{}/", small_files::short(repo));
        let read = read.map_err(|e| {
            let text = e.to_string();
            let text = text.strip_prefix(&within).unwrap_or(&text).to_owned();
            io::Error::new(e.kind(), text)
        })?;
        let file = read.and_then(|files| files.into_iter().next());
        Ok(file.map(|(_, text)| text))
    }
}

/// The roadmaps of repos in memory, for tests. Clones share the same files.
#[derive(Debug, Clone, Default)]
pub struct MemoryFiles(Arc<Mutex<BTreeMap<PathBuf, String>>>);

impl MemoryFiles {
    /// The repo's `ROADMAP.md` has this text now.
    pub fn put(&self, repo: impl Into<PathBuf>, text: &str) {
        let mut repos = self.0.lock().expect("a user of the files panicked");
        repos.insert(repo.into(), text.to_owned());
    }
}

impl RoadmapFiles for MemoryFiles {
    fn file(&self, repo: &Path) -> io::Result<Option<String>> {
        let repos = self.0.lock().expect("a user of the files panicked");
        Ok(repos.get(repo).cloned())
    }
}

#[cfg(test)]
mod tests {
    use rustix::fs::{self, Mode};

    use super::*;
    use crate::Section;

    const PLAN: &str = "# Plan\n\n## Decks show work {#decks}\n";

    fn decks() -> Vec<Section> {
        vec![Section {
            key: "decks".parse().unwrap(),
            title: "Decks show work".into(),
        }]
    }

    #[test]
    fn a_repo_without_a_roadmap_has_none_and_a_bad_one_is_named() {
        let files = MemoryFiles::default();
        let repo = Path::new("/projects/a");
        assert_eq!(read(&files, repo), Plan::NoFile);
        files.put(repo, PLAN);
        assert_eq!(read(&files, repo), Plan::Read(decks()));
        files.put(repo, "## Decks\n");
        let Plan::Bad(problem) = read(&files, repo) else {
            panic!("read");
        };
        assert!(problem.starts_with("ROADMAP.md: line 1: "), "{problem}");
    }

    #[test]
    fn the_file_on_disk_is_read_alike() {
        let repo = tempfile::tempdir().unwrap();
        assert_eq!(read(&DirFiles, repo.path()), Plan::NoFile);
        std::fs::write(repo.path().join("README.md"), "# Other\n").unwrap();
        std::fs::write(repo.path().join(FILE), PLAN).unwrap();
        assert_eq!(read(&DirFiles, repo.path()), Plan::Read(decks()));
    }

    #[test]
    fn a_link_is_named_and_not_followed() {
        let repo = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.md");
        std::fs::write(&secret, PLAN).unwrap();
        std::os::unix::fs::symlink(&secret, repo.path().join(FILE)).unwrap();
        let problem = "ROADMAP.md: not a regular file".to_owned();
        assert_eq!(read(&DirFiles, repo.path()), Plan::Bad(problem));
    }

    #[test]
    fn a_fifo_is_named_and_never_waited_for() {
        let repo = tempfile::tempdir().unwrap();
        let mode = Mode::RUSR | Mode::WUSR;
        let path = repo.path().join(FILE);
        fs::mknodat(fs::CWD, path, fs::FileType::Fifo, mode, 0).unwrap();
        let problem = "ROADMAP.md: not a regular file".to_owned();
        assert_eq!(read(&DirFiles, repo.path()), Plan::Bad(problem));
    }

    #[test]
    fn a_roadmap_larger_than_64_kib_is_refused_by_name() {
        let repo = tempfile::tempdir().unwrap();
        let most = PLAN.to_owned() + &"x".repeat(usize::try_from(MOST).unwrap() - PLAN.len());
        std::fs::write(repo.path().join(FILE), &most).unwrap();
        assert_eq!(read(&DirFiles, repo.path()), Plan::Read(decks()));
        std::fs::write(repo.path().join(FILE), most + "x").unwrap();
        let problem = "ROADMAP.md: larger than 64 KiB".to_owned();
        assert_eq!(read(&DirFiles, repo.path()), Plan::Bad(problem));
    }
}
