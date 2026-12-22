//! What is known of the sessions that Ludwig runs, from the looks so far.

use bus::RepoName;
use repos::Repo;
use runner::{Found, Run, Runner, UnitsError};

pub struct Runs {
    pub known: Vec<Known>,
    /// What the operator runs to join a session.
    pub ludwig: String,
    /// What is wrong for as long as the daemon runs.
    lasting: Vec<String>,
    /// What is wrong with the repos' own doors.
    pub doors: Vec<String>,
    /// What went wrong at the latest look.
    latest: Vec<String>,
}

/// The latest look at a repo's run failed, so what runs for it can't be told now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stale;

pub struct Known {
    pub name: RepoName,
    /// `None` if the repo isn't on the operator's list.
    pub listed: Option<Repo>,
    /// `None` if it was never read.
    pub run: Option<Run>,
    /// Whether the latest look failed, so that `run` is from an earlier one.
    pub stale: bool,
}

impl Runs {
    /// Before the first look.
    pub fn new(runner: &Runner, lasting: Vec<String>) -> Self {
        let known = runner.repos().iter().map(|repo| Known {
            name: repo.name.clone(),
            listed: Some(repo.clone()),
            run: None,
            stale: false,
        });
        Self {
            known: known.collect(),
            ludwig: runner.ludwig().display().to_string(),
            lasting,
            doors: Vec::new(),
            latest: Vec::new(),
        }
    }

    /// Take in a look. Where it failed, the last that was known stays, and is stale.
    pub fn take_in(&mut self, look: Result<Vec<Found>, UnitsError>) {
        self.latest.clear();
        let found = match look {
            Ok(found) => found,
            Err(error) => {
                self.latest.push(error.to_string());
                for known in &mut self.known {
                    known.stale = known.run.is_some();
                }
                return;
            }
        };
        let mut before = std::mem::take(&mut self.known);
        for Found { repo: name, run } in found {
            let at = before.iter().position(|known| known.name == name);
            let old = at.map(|at| before.remove(at));
            let (listed, last) = old.map_or((None, None), |old| (old.listed, old.run));
            let (run, stale) = match run {
                Ok(run) => (Some(run), false),
                Err(error) => {
                    self.latest.push(format!("{name}: {error}"));
                    let stale = last.is_some();
                    (last, stale)
                }
            };
            self.known.push(Known {
                name,
                listed,
                run,
                stale,
            });
        }
    }

    /// What is known to run for the repo, if anything is. What an earlier look found is no
    /// longer known, so a failed latest look is [`Stale`].
    pub fn run_of(&self, repo: &RepoName) -> Result<Option<&Run>, Stale> {
        let Some(known) = self.known.iter().find(|known| known.name == *repo) else {
            return Ok(None);
        };
        if known.stale {
            return Err(Stale);
        }
        Ok(known.run.as_ref())
    }

    pub fn problems(&self) -> impl Iterator<Item = String> {
        let now = self.doors.iter().chain(&self.latest);
        self.lasting.iter().chain(now).cloned()
    }
}
