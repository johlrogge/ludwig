//! The sessions that Ludwig runs: at most one for each repo on the operator's list.
//!
//! [`Runner`] decides, and [`Units`] is what keeps the processes. That is systemd, so they
//! live on while Ludwig restarts, and what runs is asked of it and never made up: what
//! can't be told is an error.

mod group;
mod instance;
mod last;
mod memory;
mod systemd;
mod trace;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use bus::RepoName;
use chrono::{DateTime, Utc};
use program::Missing;
use repos::{Bytes, Repo};
use serde::{Deserialize, Serialize};

pub use instance::Instance;
pub use last::{LINES, Last, last_lines};
pub use memory::MemoryUnits;
pub use systemd::{Programs, SystemdUnits};
pub use trace::relayed;

/// What all sessions of one Ludwig may use together.
pub const TOTAL_MEMORY: Bytes = Bytes::gb(20);

/// What Ludwig runs for a repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Run {
    Stopped,
    /// Also while it is being stopped, until its last process is gone.
    Running {
        id: RunId,
        since: DateTime<Utc>,
        usage: Usage,
        /// Where it runs. The list may have changed since it started.
        dir: PathBuf,
        /// The most memory that it may use.
        limit: Bytes,
        /// Whether it was started in a sandbox.
        isolated: bool,
    },
    /// systemd has given up on it, and these processes are still there.
    LeftBehind {
        processes: usize,
    },
    /// It ended without being asked to, and not well. That stays until the next start.
    Failed {
        /// `None` if nobody knows.
        at: Option<DateTime<Utc>>,
        why: Why,
        /// How it began; `None` if that isn't known.
        begun: Option<Begun>,
        /// What its terminal showed last.
        last: Last,
    },
}

/// How a run began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Begun {
    pub conversation: Conversation,
    /// When its unit started.
    pub at: DateTime<Utc>,
}

/// Tells a run from every other, also of the same repo.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RunId(pub String);

/// What all processes of a run use together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub memory: Bytes,
    pub processes: usize,
    /// The processor time that they used since the run started: `usage_usec` in its control
    /// group's `cpu.stat`, the counter that systemd's `CPUUsageNSec` reports too.
    pub cpu: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    OutOfMemory(Memory),
    ExitCode(u8),
    /// It began, and is gone without a record of how it ended.
    Lost,
    NeverBegan,
    /// There is a record of how it ended, but a broken one.
    Unreadable,
}

/// Whose memory ran out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Memory {
    Own,
    Shared,
    Computer,
    Unsure,
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        /// What a shell says when it can't find a program.
        const NOT_FOUND: u8 = 127;
        match self {
            Self::OutOfMemory(Memory::Own) => write!(f, "it used more memory than its limit"),
            Self::OutOfMemory(Memory::Shared) => write!(
                f,
                "all sessions together used more memory than the {TOTAL_MEMORY} they share"
            ),
            Self::OutOfMemory(Memory::Computer) => {
                write!(f, "the computer ran out of memory")
            }
            Self::OutOfMemory(Memory::Unsure) => write!(
                f,
                "memory ran out: it reached its own limit, or all sessions together \
                 reached the {TOTAL_MEMORY} they share"
            ),
            Self::ExitCode(NOT_FOUND) => {
                write!(f, "a program was not found (exit code {NOT_FOUND})")
            }
            Self::ExitCode(code) => write!(f, "it ended with exit code {code}"),
            Self::Lost => write!(f, "it was ended from outside, and left no word of why"),
            Self::NeverBegan => write!(f, "its terminal did not start"),
            Self::Unreadable => write!(f, "it ended, but the record of how can't be read"),
        }
    }
}

/// How a session begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conversation {
    New,
    /// Go on with the repo's latest one.
    Latest,
}

/// Something that couldn't be done, in words for the operator.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct UnitsError(pub String);

impl From<Missing> for UnitsError {
    fn from(missing: Missing) -> Self {
        Self(missing.to_string())
    }
}

/// What was found for one repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub repo: RepoName,
    pub run: Result<Run, UnitsError>,
}

/// What keeps the processes: one unit for each repo.
pub trait Units: Send + Sync {
    /// Start the repo's unit, which isn't running. What is left of an earlier run is
    /// forgotten.
    fn start(&self, repo: &Repo, conversation: Conversation) -> Result<(), UnitsError>;

    /// Begin to end every process in the repo's unit. It is running until they are gone.
    fn stop(&self, repo: &RepoName) -> Result<(), UnitsError>;

    /// What there is for each of the repos, in the same order. After those, the units of
    /// other repos that have a process, or may have.
    fn list(&self, repos: &[Repo]) -> Result<Vec<Found>, UnitsError>;

    /// Whether the operator has the repo's session open in a terminal now, with `ludwig
    /// join`. Units that can't tell say so.
    fn joined(&self, repo: &RepoName) -> Result<bool, UnitsError> {
        Err(UnitsError(format!("cannot tell whether {repo} is joined")))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RunnerError {
    #[error("{0} is not on the list of repos that Ludwig starts sessions for")]
    NotManaged(RepoName),
    #[error("a session of {0} runs already")]
    RunsAlready(RepoName),
    #[error("a session of {other} runs already in the directory of {repo}")]
    DirectoryInUse { repo: RepoName, other: RepoName },
    #[error("an earlier session of {repo} left {} behind", count(.processes))]
    LeftBehind { repo: RepoName, processes: usize },
    #[error("nothing runs for {0}")]
    NothingRuns(RepoName),
    #[error("that session of {0} has ended; the one that runs now is another")]
    AnotherRuns(RepoName),
    #[error(transparent)]
    Units(#[from] UnitsError),
}

/// In words for the operator.
pub fn count(processes: &usize) -> String {
    match processes {
        1 => "1 process".to_owned(),
        n => format!("{n} processes"),
    }
}

pub struct Runner {
    repos: Vec<Repo>,
    /// What the operator runs to join a session.
    ludwig: PathBuf,
    units: Box<dyn Units>,
    /// Held from looking at what runs until it is changed. Nothing else starts these
    /// units, so a run can't be replaced by another in between. systemd may take its time,
    /// so whoever waits for this must have nothing else to do.
    changing: Mutex<()>,
}

impl Runner {
    pub fn new(repos: Vec<Repo>, units: impl Units + 'static) -> Self {
        Self {
            repos,
            ludwig: "ludwig".into(),
            units: Box::new(units),
            changing: Mutex::new(()),
        }
    }

    /// `ludwig` is only on the PATH in a devenv shell; with its full path, joining a
    /// session works in any terminal.
    pub fn joined_with(self, ludwig: PathBuf) -> Self {
        Self { ludwig, ..self }
    }

    pub fn ludwig(&self) -> &Path {
        &self.ludwig
    }

    /// Those on the operator's list, in its order.
    pub fn repos(&self) -> &[Repo] {
        &self.repos
    }

    /// What there is for each of the [repos](Self::repos), and then for others that still
    /// have a process.
    pub fn list(&self) -> Result<Vec<Found>, UnitsError> {
        self.units.list(&self.repos)
    }

    /// Whether the operator has the repo's session open in a terminal now.
    pub fn joined(&self, name: &RepoName) -> Result<bool, UnitsError> {
        self.units.joined(name)
    }

    pub fn start(&self, name: &RepoName, conversation: Conversation) -> Result<(), RunnerError> {
        let repo = self.repos.iter().find(|repo| repo.name == *name);
        let repo = repo.ok_or_else(|| RunnerError::NotManaged(name.clone()))?;
        let _changing = self.changing();
        let found = self.list()?;
        // Where the directory is really, as it is for a process in it.
        let dir = repo.dir.canonicalize().unwrap_or_else(|_| repo.dir.clone());
        for Found { repo: other, run } in &found {
            match run {
                Ok(Run::Running { dir: used, .. }) if other != name && *used == dir => {
                    return Err(RunnerError::DirectoryInUse {
                        repo: name.clone(),
                        other: other.clone(),
                    });
                }
                _ => {}
            }
        }
        match run_of(found, name)? {
            Run::Running { .. } => Err(RunnerError::RunsAlready(name.clone())),
            Run::LeftBehind { processes } => Err(RunnerError::LeftBehind {
                repo: name.clone(),
                processes,
            }),
            Run::Stopped | Run::Failed { .. } => Ok(self.units.start(repo, conversation)?),
        }
    }

    /// Begin to end everything in this run, and never in a newer one.
    pub fn stop(&self, name: &RepoName, run: &RunId) -> Result<(), RunnerError> {
        let _changing = self.changing();
        match self.look(name)? {
            Run::Running { id, .. } if id == *run => Ok(self.units.stop(name)?),
            Run::Running { .. } => Err(RunnerError::AnotherRuns(name.clone())),
            Run::LeftBehind { processes } => Err(RunnerError::LeftBehind {
                repo: name.clone(),
                processes,
            }),
            Run::Stopped | Run::Failed { .. } => Err(RunnerError::NothingRuns(name.clone())),
        }
    }

    /// What there is for a repo now, on the list or not.
    pub fn look(&self, name: &RepoName) -> Result<Run, RunnerError> {
        run_of(self.list()?, name)
    }

    fn changing(&self) -> MutexGuard<'_, ()> {
        self.changing.lock().expect("a start or a stop panicked")
    }
}

/// A repo that isn't among them is neither on the list nor has a process.
fn run_of(found: Vec<Found>, name: &RepoName) -> Result<Run, RunnerError> {
    let found = found.into_iter().find(|found| found.repo == *name);
    let found = found.ok_or_else(|| RunnerError::NotManaged(name.clone()))?;
    Ok(found.run?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn name(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    fn repo(n: &str) -> Repo {
        Repo {
            name: name(n),
            dir: format!("/projects/{n}").into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color: None,
            commands: Default::default(),
        }
    }

    fn now() -> DateTime<Utc> {
        "2026-12-21T11:03:00Z".parse().unwrap()
    }

    /// Ludwig and utsikt are on the list.
    fn runner() -> (Runner, MemoryUnits) {
        let units = MemoryUnits::new(now);
        let repos = ["ludwig", "utsikt"].map(repo).into();
        (Runner::new(repos, units.clone()), units)
    }

    fn id_of(runner: &Runner, repo: &RepoName) -> RunId {
        match runner.look(repo).unwrap() {
            Run::Running { id, .. } => id,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_session_starts_and_stops() {
        let (runner, units) = runner();
        let repo = name("utsikt");
        let stopped = |n| Found {
            repo: name(n),
            run: Ok(Run::Stopped),
        };
        assert_eq!(
            runner.list().unwrap(),
            [stopped("ludwig"), stopped("utsikt")]
        );
        runner.start(&repo, Conversation::Latest).unwrap();
        let usage = Usage {
            memory: Bytes::gb(1),
            processes: 14,
            cpu: Duration::from_secs(3),
        };
        units.uses(&repo, usage);
        let id = id_of(&runner, &repo);
        let running = Run::Running {
            id: id.clone(),
            since: now(),
            usage,
            dir: "/projects/utsikt".into(),
            limit: Bytes::gb(8),
            isolated: true,
        };
        assert_eq!(runner.look(&repo), Ok(running));
        assert_eq!(units.started(), [(repo.clone(), Conversation::Latest)]);

        runner.stop(&repo, &id).unwrap();
        assert_eq!(runner.look(&repo), Ok(Run::Stopped));
    }

    #[test]
    fn a_stop_ends_the_run_it_names_and_no_newer_one() {
        let (runner, units) = runner();
        let repo = name("ludwig");
        runner.start(&repo, Conversation::New).unwrap();
        let old = id_of(&runner, &repo);
        units.becomes(&repo, Run::Stopped);
        let nothing_runs = RunnerError::NothingRuns(repo.clone());
        assert_eq!(runner.stop(&repo, &old), Err(nothing_runs));
        runner.start(&repo, Conversation::New).unwrap();
        let new = id_of(&runner, &repo);
        assert_ne!(old, new);
        let another = RunnerError::AnotherRuns(repo.clone());
        assert_eq!(runner.stop(&repo, &old), Err(another));
        assert_eq!(id_of(&runner, &repo), new);
        runner.stop(&repo, &new).unwrap();
        assert_eq!(runner.look(&repo), Ok(Run::Stopped));
    }

    #[test]
    fn what_does_not_fit_is_refused() {
        let (runner, units) = runner();
        let (known, unknown) = (name("utsikt"), name("mdma"));
        let start = |repo| runner.start(repo, Conversation::New);
        let not_managed = RunnerError::NotManaged(unknown.clone());
        assert_eq!(start(&unknown), Err(not_managed.clone()));
        let id = RunId("run-1".into());
        assert_eq!(runner.stop(&unknown, &id), Err(not_managed));
        let nothing_runs = RunnerError::NothingRuns(known.clone());
        assert_eq!(runner.stop(&known, &id), Err(nothing_runs));
        start(&known).unwrap();
        assert_eq!(start(&known), Err(RunnerError::RunsAlready(known.clone())));
        assert_eq!(units.started().len(), 1);
    }

    #[test]
    fn starting_twice_at_the_same_time_starts_one() {
        let (runner, units) = runner();
        let started = thread::scope(|scope| {
            let start = || runner.start(&name("utsikt"), Conversation::New).is_ok();
            let threads: Vec<_> = (0..8).map(|_| scope.spawn(start)).collect();
            let results = threads.into_iter().map(|t| t.join().unwrap());
            results.filter(|started| *started).count()
        });
        assert_eq!(started, 1);
        assert_eq!(units.started().len(), 1);
    }

    #[test]
    fn a_failure_stays_until_the_next_start() {
        let (runner, units) = runner();
        let repo = name("ludwig");
        let start = || runner.start(&repo, Conversation::New);
        start().unwrap();
        let id = id_of(&runner, &repo);
        let failed = Run::Failed {
            at: Some(now()),
            why: Why::ExitCode(7),
            begun: None,
            last: Last(vec!["No conversation found".into()]),
        };
        units.becomes(&repo, failed.clone());
        let nothing_runs = RunnerError::NothingRuns(repo.clone());
        assert_eq!(runner.stop(&repo, &id), Err(nothing_runs));
        assert_eq!(runner.look(&repo), Ok(failed));
        start().unwrap();
        assert!(matches!(runner.look(&repo), Ok(Run::Running { .. })));
    }

    #[test]
    fn a_repo_with_processes_left_behind_does_not_start() {
        let (runner, units) = runner();
        let repo = name("ludwig");
        units.becomes(&repo, Run::LeftBehind { processes: 2 });
        let started = runner.start(&repo, Conversation::New).unwrap_err();
        assert_eq!(
            started.to_string(),
            "an earlier session of ludwig left 2 processes behind"
        );
        assert_eq!(runner.stop(&repo, &RunId("run-1".into())), Err(started));
    }

    #[test]
    fn a_session_outlives_its_place_on_the_list() {
        let units = MemoryUnits::new(now);
        let before = Runner::new(vec![repo("mdma")], units.clone());
        let mdma = name("mdma");
        before.start(&mdma, Conversation::New).unwrap();

        // The repo has another name now, in the same directory.
        let renamed = Repo {
            name: name("beacon"),
            ..repo("mdma")
        };
        let runner = Runner::new(vec![renamed, repo("utsikt")], units.clone());
        let found: Vec<_> = runner.list().unwrap();
        let names: Vec<_> = found.iter().map(|f| f.repo.to_string()).collect();
        assert_eq!(names, ["beacon", "utsikt", "mdma"]);
        let second = runner.start(&name("beacon"), Conversation::New);
        assert_eq!(
            second.unwrap_err().to_string(),
            "a session of mdma runs already in the directory of beacon"
        );
        assert!(matches!(
            runner.start(&mdma, Conversation::New),
            Err(RunnerError::NotManaged(_))
        ));
        runner.start(&name("utsikt"), Conversation::New).unwrap();

        runner.stop(&mdma, &id_of(&runner, &mdma)).unwrap();
        assert_eq!(runner.look(&mdma), Err(RunnerError::NotManaged(mdma)));
        runner.start(&name("beacon"), Conversation::New).unwrap();
    }

    #[test]
    fn what_cannot_be_told_is_an_error_for_that_repo_alone() {
        let (runner, units) = runner();
        let [ludwig, utsikt] = ["ludwig", "utsikt"].map(name);
        let why = UnitsError("no idea".into());
        units.hide(&utsikt, Some(why.clone()));
        assert_eq!(runner.look(&utsikt), Err(why.clone().into()));
        let start = |repo| runner.start(repo, Conversation::New);
        assert_eq!(start(&utsikt), Err(why.clone().into()));
        start(&ludwig).unwrap();

        units.fail(Some(why.clone()));
        assert_eq!(runner.list(), Err(why.clone()));
        assert_eq!(start(&utsikt), Err(why.into()));
        assert_eq!(units.started().len(), 1);
    }

    #[test]
    fn a_reason_is_a_sentence() {
        for (why, text) in [
            (
                Why::OutOfMemory(Memory::Own),
                "it used more memory than its limit",
            ),
            (
                Why::OutOfMemory(Memory::Shared),
                "all sessions together used more memory than the 20 GB they share",
            ),
            (
                Why::OutOfMemory(Memory::Unsure),
                "memory ran out: it reached its own limit, or all sessions together \
                 reached the 20 GB they share",
            ),
            (Why::ExitCode(7), "it ended with exit code 7"),
            (
                Why::ExitCode(127),
                "a program was not found (exit code 127)",
            ),
        ] {
            assert_eq!(why.to_string(), text);
        }
    }
}
