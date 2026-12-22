//! Where the goals files come from: a repo's `tests/` directory on disk, or memory in
//! tests. Both are read and parsed the same way, by [`read`].

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::{Ledger, Target, freshness, parse_goals, parse_record};

pub use small_files::Named;

/// The goals files of repos.
pub trait GoalFiles: Send + Sync {
    /// Every `.goals` and `.findings` file in the `tests` directory of `repo`; `None` if
    /// there is no such directory. An error names what couldn't be read, from `tests`.
    fn files(&self, repo: &Path) -> io::Result<Option<Vec<Named>>>;
}

const GOALS: &str = ".goals";
const FINDINGS: &str = ".findings";

/// Read and parse the goals of the repo in `repo`, and of each target the header of its
/// findings record.
pub fn read(files: &dyn GoalFiles, repo: &Path) -> Ledger {
    let files = match files.files(repo) {
        Ok(None) => return Ledger::NoFile,
        Ok(Some(files)) => files,
        Err(error) => return Ledger::Bad(error.to_string()),
    };
    let texts: BTreeMap<&str, &str> = files
        .iter()
        .filter(|(name, _)| is_kept(name))
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let mut targets = Vec::new();
    for (name, text) in &texts {
        let Some(target) = name.strip_suffix(GOALS) else {
            continue;
        };
        let goals = match parse_goals(text) {
            Ok(goals) => goals,
            Err(e) => return Ledger::Bad(format!("tests/{name}: {e}")),
        };
        let findings = format!("{target}{FINDINGS}");
        let record = texts.get(findings.as_str()).map(|text| parse_record(text));
        let record = match record.transpose() {
            Ok(record) => record,
            Err(e) => return Ledger::Bad(format!("tests/{findings}: {e}")),
        };
        targets.push(Target {
            name: target.to_owned(),
            fresh: freshness(&goals, record.as_ref(), target),
            goals: goals.goals,
        });
    }
    if targets.is_empty() {
        Ledger::NoFile
    } else {
        Ledger::Read(targets)
    }
}

/// A target's goals or its record: `.goals` or `.findings` after a name.
fn is_kept(name: &str) -> bool {
    let named = |suffix| {
        name.strip_suffix(suffix)
            .is_some_and(|stem| !stem.is_empty())
    };
    named(GOALS) || named(FINDINGS)
}

/// The files on disk. A session controls its repo, so nothing is followed: `tests` must
/// be a directory of its own, of at most [`MOST_FILES`] goals files and records, and each
/// a regular file in it, of at most [`MOST`] bytes. Anything else refuses the whole directory, naming the file.
#[derive(Debug, Clone, Copy, Default)]
pub struct DirFiles;

/// The most bytes that a goals file or a findings record may have.
pub const MOST: u64 = 1024 * 1024;

/// The most goals files and records, together, that `tests` may have.
pub const MOST_FILES: usize = 64;

impl GoalFiles for DirFiles {
    fn files(&self, repo: &Path) -> io::Result<Option<Vec<Named>>> {
        let limits = small_files::Limits {
            files: MOST_FILES,
            bytes: MOST,
        };
        small_files::read_dir(&repo.join("tests"), is_kept, limits)
    }
}

/// The `tests` directories of repos in memory, for tests. Clones share the same files.
#[derive(Debug, Clone, Default)]
pub struct MemoryFiles(Arc<Mutex<BTreeMap<PathBuf, Vec<Named>>>>);

impl MemoryFiles {
    /// The `tests` directory of `repo` has these files now, and no others.
    pub fn put(&self, repo: impl Into<PathBuf>, files: &[(&str, &str)]) {
        let files = files
            .iter()
            .map(|(n, t)| ((*n).to_owned(), (*t).to_owned()));
        let mut repos = self.0.lock().expect("a user of the files panicked");
        repos.insert(repo.into(), files.collect());
    }
}

impl GoalFiles for MemoryFiles {
    fn files(&self, repo: &Path) -> io::Result<Option<Vec<Named>>> {
        let repos = self.0.lock().expect("a user of the files panicked");
        Ok(repos.get(repo).cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fresh, Stale};

    const HEADER: &str =
        r#"{"type":"header","format":"mikado-test goals","version":1,"source":"7c9a"}"#;
    const TOP: &str = r#"{"type":"goal","name":"spec::Top","title":"Top","rank":1,"parents":[],"subgoals":[],"state":"done","open":0,"failing":[],"prose":"","next":[]}"#;
    const RECORD: &str = "mikado-test findings 1\ncrate a 0.1.0\nsource 7c9a\ntarget spec\n\n";

    fn goals() -> String {
        format!("{HEADER}\n{TOP}\n")
    }

    #[test]
    fn a_repo_without_goals_files_has_none() {
        let files = MemoryFiles::default();
        let repo = Path::new("/projects/a");
        assert_eq!(read(&files, repo), Ledger::NoFile);
        files.put(repo, &[("spec.findings", RECORD), ("spec.rs", "")]);
        assert_eq!(read(&files, repo), Ledger::NoFile);
    }

    #[test]
    fn each_target_with_goals_is_read_with_its_freshness() {
        let files = MemoryFiles::default();
        let repo = Path::new("/projects/a");
        let goals = goals();
        let other = RECORD.replace("7c9a", "0000").replace("spec", "roadmap");
        files.put(
            repo,
            &[
                ("spec.goals", &goals),
                ("spec.findings", RECORD),
                ("roadmap.goals", &goals),
                ("roadmap.findings", &other),
                ("lone.goals", &goals),
            ],
        );
        let Ledger::Read(targets) = read(&files, repo) else {
            panic!("not read");
        };
        let read: Vec<_> = targets
            .iter()
            .map(|t| (t.name.as_str(), t.fresh.clone()))
            .collect();
        assert_eq!(
            read,
            [
                ("lone", Fresh::NotFresh(Stale::NoRecord)),
                ("roadmap", Fresh::NotFresh(Stale::OtherRun)),
                ("spec", Fresh::Fresh),
            ]
        );
        assert_eq!(targets[2].goals[0].name, "spec::Top");
    }

    #[test]
    fn a_bad_goals_file_or_record_is_named_and_a_copied_record_is_not_fresh() {
        let files = MemoryFiles::default();
        let repo = Path::new("/projects/a");
        files.put(repo, &[("spec.goals", "{}\n")]);
        let problem = "tests/spec.goals: line 1: not a header of mikado-test goals";
        assert_eq!(read(&files, repo), Ledger::Bad(problem.into()));
        files.put(repo, &[("spec.goals", &goals()), ("spec.findings", "x\n")]);
        let problem = "tests/spec.findings: not a record of mikado-test findings";
        assert_eq!(read(&files, repo), Ledger::Bad(problem.into()));
        let roadmap = RECORD.replace("target spec", "target roadmap");
        let goals = goals();
        files.put(
            repo,
            &[
                ("spec.goals", &goals),
                ("spec.findings", &roadmap),
                ("roadmap.goals", &goals),
                ("roadmap.findings", &roadmap),
            ],
        );
        let Ledger::Read(targets) = read(&files, repo) else {
            panic!("not read");
        };
        let fresh: Vec<_> = targets
            .iter()
            .map(|t| (t.name.as_str(), t.fresh.clone()))
            .collect();
        let copied = Stale::OtherTarget(Some("roadmap".into()));
        assert_eq!(
            fresh,
            [("roadmap", Fresh::Fresh), ("spec", Fresh::NotFresh(copied))]
        );
    }

    #[test]
    fn the_files_on_disk_are_read_alike_and_links_are_not_followed() {
        let repo = tempfile::tempdir().unwrap();
        assert_eq!(read(&DirFiles, repo.path()), Ledger::NoFile);
        let tests = repo.path().join("tests");
        std::fs::create_dir(&tests).unwrap();
        std::fs::write(tests.join("spec.goals"), goals()).unwrap();
        std::fs::write(tests.join("spec.findings"), RECORD).unwrap();
        std::fs::write(tests.join("spec.rs"), "fn main() {}").unwrap();
        let Ledger::Read(targets) = read(&DirFiles, repo.path()) else {
            panic!("not read");
        };
        assert_eq!(targets[0].fresh, Fresh::Fresh);

        let outside = repo.path().join("elsewhere");
        std::fs::write(&outside, RECORD).unwrap();
        std::fs::remove_file(tests.join("spec.findings")).unwrap();
        std::os::unix::fs::symlink(&outside, tests.join("spec.findings")).unwrap();
        let problem = "tests/spec.findings: not a regular file".to_owned();
        assert_eq!(read(&DirFiles, repo.path()), Ledger::Bad(problem));
    }

    #[test]
    fn a_goals_file_larger_than_1_mib_is_refused_by_name() {
        let repo = tempfile::tempdir().unwrap();
        let tests = repo.path().join("tests");
        std::fs::create_dir(&tests).unwrap();
        let large = goals() + &" ".repeat(usize::try_from(MOST).unwrap());
        std::fs::write(tests.join("spec.goals"), large).unwrap();
        let problem = "tests/spec.goals: larger than 1024 KiB".to_owned();
        assert_eq!(read(&DirFiles, repo.path()), Ledger::Bad(problem));
    }

    #[test]
    fn a_tests_directory_with_more_than_64_goals_files_and_records_is_refused() {
        let repo = tempfile::tempdir().unwrap();
        let tests = repo.path().join("tests");
        std::fs::create_dir(&tests).unwrap();
        for n in 0..MOST_FILES {
            std::fs::write(tests.join(format!("t{n}.goals")), goals()).unwrap();
        }
        std::fs::write(tests.join("spec.rs"), "").unwrap();
        assert!(matches!(read(&DirFiles, repo.path()), Ledger::Read(_)));
        std::fs::write(tests.join("more.findings"), RECORD).unwrap();
        let problem = "tests: more than 64 files to read".to_owned();
        assert_eq!(read(&DirFiles, repo.path()), Ledger::Bad(problem));
    }
}
