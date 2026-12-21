//! The sessions that Ludwig runs: at most one for each repo on the operator's list.
//!
//! [`Runner`] decides, and [`Units`] is what keeps the processes. That is systemd, so they
//! live on while Ludwig restarts, and what runs is asked of it and never remembered.

mod instance;
mod memory;
mod systemd;

use std::fmt;
use std::sync::{Mutex, MutexGuard};

use bus::RepoName;
use chrono::{DateTime, Utc};
use repos::{Bytes, Repo};
use serde::{Deserialize, Serialize};

pub use instance::Instance;
pub use memory::MemoryUnits;
pub use systemd::{MissingProgram, Programs, SystemdUnits};

/// What Ludwig runs for a repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Run {
    Stopped,
    /// Also while it is being stopped, until its last process is gone.
    Running {
        id: RunId,
        since: DateTime<Utc>,
        usage: Usage,
    },
    /// It ended by itself, and not well. That stays until the next start.
    Failed {
        at: DateTime<Utc>,
        why: Why,
    },
}

/// Tells a run from every other, also of the same repo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RunId(pub String);

/// What all processes of a run use together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub memory: Bytes,
    pub processes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    OutOfMemory,
    ExitCode(u8),
    /// What held the session is gone, and all that is known is systemd's word for it.
    Lost(String),
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        /// What a shell says when it can't find a program.
        const NOT_FOUND: u8 = 127;
        match self {
            Self::OutOfMemory => write!(f, "it used more memory than its limit"),
            Self::ExitCode(NOT_FOUND) => {
                write!(f, "a program was not found (exit code {NOT_FOUND})")
            }
            Self::ExitCode(code) => write!(f, "it ended with exit code {code}"),
            Self::Lost(result) => write!(f, "its terminal was lost ({result})"),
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

/// What keeps the processes: one unit for each repo.
pub trait Units: Send + Sync {
    /// Start the repo's unit, which isn't running. An earlier failure is forgotten.
    fn start(&self, repo: &Repo, conversation: Conversation) -> Result<(), UnitsError>;

    /// Begin to end every process in the repo's unit. It is running until they are gone.
    fn stop(&self, repo: &RepoName) -> Result<(), UnitsError>;

    /// What runs for each of the repos, in the same order.
    fn list(&self, repos: &[Repo]) -> Result<Vec<Run>, UnitsError>;
}

/// In place of units that can't be had: everything fails, and says why.
struct Unavailable(UnitsError);

impl Units for Unavailable {
    fn start(&self, _: &Repo, _: Conversation) -> Result<(), UnitsError> {
        Err(self.0.clone())
    }

    fn stop(&self, _: &RepoName) -> Result<(), UnitsError> {
        Err(self.0.clone())
    }

    fn list(&self, _: &[Repo]) -> Result<Vec<Run>, UnitsError> {
        Err(self.0.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RunnerError {
    #[error("{0} is not on the list of repos that Ludwig starts sessions for")]
    NotManaged(RepoName),
    #[error("a session of {0} runs already")]
    RunsAlready(RepoName),
    #[error("nothing runs for {0}")]
    NothingRuns(RepoName),
    #[error("that session of {0} has ended; the one that runs now is another")]
    AnotherRuns(RepoName),
    #[error(transparent)]
    Units(#[from] UnitsError),
}

pub struct Runner {
    /// Or why it isn't known which they are.
    repos: Result<Vec<Repo>, UnitsError>,
    units: Box<dyn Units>,
    /// Held from looking at what runs until it is changed. Nothing else starts these
    /// units, so a run can't be replaced by another in between.
    changing: Mutex<()>,
}

impl Runner {
    pub fn new(repos: Vec<Repo>, units: impl Units + 'static) -> Self {
        Self {
            repos: Ok(repos),
            units: Box::new(units),
            changing: Mutex::new(()),
        }
    }

    /// For when the operator's list can't be read, and why.
    pub fn without_list(why: impl ToString) -> Self {
        let why = UnitsError(why.to_string());
        Self {
            repos: Err(why.clone()),
            ..Self::new(Vec::new(), Unavailable(why))
        }
    }

    /// For repos that can't be started now, and why.
    pub fn unavailable(repos: Vec<Repo>, why: impl ToString) -> Self {
        Self::new(repos, Unavailable(UnitsError(why.to_string())))
    }

    /// In the operator's order.
    pub fn repos(&self) -> &[Repo] {
        self.repos.as_deref().unwrap_or_default()
    }

    /// What runs for each of the [repos](Self::repos).
    pub fn list(&self) -> Result<Vec<Run>, UnitsError> {
        match &self.repos {
            Err(why) => Err(why.clone()),
            Ok(repos) if repos.is_empty() => Ok(Vec::new()),
            Ok(repos) => self.units.list(repos),
        }
    }

    pub fn start(&self, name: &RepoName, conversation: Conversation) -> Result<(), RunnerError> {
        let repo = self.repo(name)?;
        let _changing = self.changing();
        match self.run_of(repo)? {
            Run::Running { .. } => Err(RunnerError::RunsAlready(name.clone())),
            Run::Stopped | Run::Failed { .. } => Ok(self.units.start(repo, conversation)?),
        }
    }

    /// Begin to end everything in this run, and never in a newer one.
    pub fn stop(&self, name: &RepoName, run: &RunId) -> Result<(), RunnerError> {
        self.stop_if(name, |running| running == run).map(drop)
    }

    /// Begin to end whatever runs for the repo now. Returns what that is.
    pub fn stop_current(&self, name: &RepoName) -> Result<(RunId, Usage), RunnerError> {
        self.stop_if(name, |_| true)
    }

    fn stop_if(
        &self,
        name: &RepoName,
        wanted: impl FnOnce(&RunId) -> bool,
    ) -> Result<(RunId, Usage), RunnerError> {
        let repo = self.repo(name)?;
        let _changing = self.changing();
        match self.run_of(repo)? {
            Run::Running { id, usage, .. } if wanted(&id) => {
                self.units.stop(name)?;
                Ok((id, usage))
            }
            Run::Running { .. } => Err(RunnerError::AnotherRuns(name.clone())),
            Run::Stopped | Run::Failed { .. } => Err(RunnerError::NothingRuns(name.clone())),
        }
    }

    /// Whether this run still has a process.
    pub fn runs(&self, name: &RepoName, run: &RunId) -> Result<bool, RunnerError> {
        let now = self.run_of(self.repo(name)?)?;
        Ok(matches!(now, Run::Running { id, .. } if id == *run))
    }

    fn repo(&self, name: &RepoName) -> Result<&Repo, RunnerError> {
        let repos = self.repos.as_ref().map_err(Clone::clone)?;
        let repo = repos.iter().find(|repo| repo.name == *name);
        repo.ok_or_else(|| RunnerError::NotManaged(name.clone()))
    }

    fn run_of(&self, repo: &Repo) -> Result<Run, UnitsError> {
        let runs = self.units.list(std::slice::from_ref(repo))?;
        let run = runs.into_iter().next();
        run.ok_or_else(|| UnitsError(format!("cannot tell what runs for {}", repo.name)))
    }

    fn changing(&self) -> MutexGuard<'_, ()> {
        self.changing.lock().expect("a start or a stop panicked")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn name(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    fn repos() -> Vec<Repo> {
        ["ludwig", "utsikt"]
            .map(|n| Repo {
                name: name(n),
                dir: format!("/projects/{n}").into(),
                memory: Bytes::gb(8),
            })
            .into()
    }

    fn now() -> DateTime<Utc> {
        "2026-12-21T11:03:00Z".parse().unwrap()
    }

    fn runner() -> (Runner, MemoryUnits) {
        let units = MemoryUnits::new(now);
        (Runner::new(repos(), units.clone()), units)
    }

    fn id_of(runner: &Runner, repo: usize) -> RunId {
        match runner.list().unwrap().swap_remove(repo) {
            Run::Running { id, .. } => id,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_session_starts_and_stops() {
        let (runner, units) = runner();
        let repo = name("utsikt");
        assert_eq!(runner.list().unwrap(), [Run::Stopped, Run::Stopped]);
        runner.start(&repo, Conversation::Latest).unwrap();
        let usage = Usage {
            memory: Bytes::gb(1),
            processes: 14,
        };
        units.uses(&repo, usage);
        let id = id_of(&runner, 1);
        let running = Run::Running {
            id: id.clone(),
            since: now(),
            usage,
        };
        assert_eq!(runner.list().unwrap(), [Run::Stopped, running]);
        assert_eq!(units.started(), [(repo.clone(), Conversation::Latest)]);
        assert_eq!(runner.runs(&repo, &id), Ok(true));

        assert_eq!(runner.stop_current(&repo), Ok((id.clone(), usage)));
        assert_eq!(runner.runs(&repo, &id), Ok(false));
        assert_eq!(runner.list().unwrap(), [Run::Stopped, Run::Stopped]);
    }

    #[test]
    fn a_stop_ends_the_run_it_names_and_no_newer_one() {
        let (runner, units) = runner();
        let repo = name("ludwig");
        runner.start(&repo, Conversation::New).unwrap();
        let old = id_of(&runner, 0);
        units.end(&repo, None);
        assert_eq!(
            runner.stop(&repo, &old),
            Err(RunnerError::NothingRuns(repo.clone()))
        );
        runner.start(&repo, Conversation::New).unwrap();
        let new = id_of(&runner, 0);
        assert_ne!(old, new);
        assert_eq!(
            runner.stop(&repo, &old),
            Err(RunnerError::AnotherRuns(repo.clone()))
        );
        assert_eq!(runner.runs(&repo, &old), Ok(false));
        assert_eq!(runner.runs(&repo, &new), Ok(true));
        runner.stop(&repo, &new).unwrap();
        assert_eq!(runner.list().unwrap()[0], Run::Stopped);
    }

    #[test]
    fn what_does_not_fit_is_refused() {
        let (runner, units) = runner();
        let (known, unknown) = (name("utsikt"), name("mdma"));
        let start = |repo| runner.start(repo, Conversation::New);
        let not_managed = RunnerError::NotManaged(unknown.clone());
        assert_eq!(start(&unknown), Err(not_managed.clone()));
        assert_eq!(runner.stop_current(&unknown), Err(not_managed.clone()));
        let id = RunId("run-1".into());
        assert_eq!(runner.stop(&unknown, &id), Err(not_managed));
        let nothing_runs = RunnerError::NothingRuns(known.clone());
        assert_eq!(runner.stop_current(&known), Err(nothing_runs));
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
        units.end(&repo, Some(Why::ExitCode(7)));
        let failed = Run::Failed {
            at: now(),
            why: Why::ExitCode(7),
        };
        assert_eq!(runner.list().unwrap()[0], failed);
        assert_eq!(
            runner.stop_current(&repo),
            Err(RunnerError::NothingRuns(repo.clone()))
        );
        assert_eq!(runner.list().unwrap()[0], failed);
        start().unwrap();
        assert!(matches!(runner.list().unwrap()[0], Run::Running { .. }));

        units.end(&repo, None);
        assert_eq!(runner.list().unwrap()[0], Run::Stopped);
    }

    #[test]
    fn without_units_everything_says_why() {
        let why = UnitsError("dtach is missing".into());
        let runner = Runner::unavailable(repos(), &why);
        let repo = name("utsikt");
        assert_eq!(runner.list(), Err(why.clone()));
        let failed = RunnerError::Units(why.clone());
        let started = runner.start(&repo, Conversation::New);
        assert_eq!(started, Err(failed.clone()));
        assert_eq!(runner.stop_current(&repo), Err(failed));

        let nothing_managed = Runner::unavailable(Vec::new(), &why);
        assert_eq!(nothing_managed.list(), Ok(Vec::new()));

        let no_list = Runner::without_list(&why);
        assert_eq!(no_list.repos(), []);
        assert_eq!(no_list.list(), Err(why.clone()));
        let started = no_list.start(&repo, Conversation::New);
        assert_eq!(started, Err(RunnerError::Units(why)));
    }

    #[test]
    fn a_reason_is_a_sentence() {
        for (why, text) in [
            (Why::OutOfMemory, "it used more memory than its limit"),
            (Why::ExitCode(7), "it ended with exit code 7"),
            (
                Why::ExitCode(127),
                "a program was not found (exit code 127)",
            ),
            (Why::Lost("signal".into()), "its terminal was lost (signal)"),
        ] {
            assert_eq!(why.to_string(), text);
        }
    }
}
