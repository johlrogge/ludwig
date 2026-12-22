//! What is known of the issues and the goals of the listed repos, from the looks so far.
//! Their files are a source, not facts: only directories on the operator's list are read,
//! never one that a session names.

use std::path::PathBuf;

use bus::RepoName;
use chrono::{DateTime, TimeDelta, Utc};
use goals::Ledger;
use issue::Shelf;
use runner::Runner;

/// For how long a look tells what the files say now.
const FRESH: TimeDelta = TimeDelta::seconds(10);

pub struct Shelves(Vec<Listed>);

struct Listed {
    repo: RepoName,
    /// Its root, where `issues` and `tests` are.
    dir: PathBuf,
    /// The latest look, and when it began; `None` before the first, or after a while.
    latest: Option<(Look, DateTime<Utc>)>,
}

/// What one look at a repo found.
pub struct Look {
    pub issues: Shelf,
    pub goals: Ledger,
}

impl Shelves {
    /// Before the first look.
    pub fn new(runner: &Runner) -> Self {
        let listed = runner.repos().iter().map(|repo| Listed {
            repo: repo.name.clone(),
            dir: repo.dir.clone(),
            latest: None,
        });
        Self(listed.collect())
    }

    /// The listed repos, in the operator's order.
    pub fn repos(&self) -> impl Iterator<Item = &RepoName> {
        self.0.iter().map(|listed| &listed.repo)
    }

    /// Where to look: each repo's root.
    pub fn dirs(&self) -> Vec<(RepoName, PathBuf)> {
        let dirs = self.0.iter().map(|l| (l.repo.clone(), l.dir.clone()));
        dirs.collect()
    }

    /// Take in a look that began `at` this time.
    pub fn take_in(&mut self, looks: Vec<(RepoName, Look)>, at: DateTime<Utc>) {
        for (repo, look) in looks {
            if let Some(listed) = self.0.iter_mut().find(|l| l.repo == repo) {
                listed.latest = Some((look, at));
            }
        }
    }

    /// The look takes too long: what an earlier one found isn't shown as current.
    pub fn give_up(&mut self, why: &str, now: DateTime<Utc>) {
        for listed in &mut self.0 {
            let look = Look {
                issues: Shelf::Bad(format!("issues: {why}")),
                goals: Ledger::Bad(format!("goals: {why}")),
            };
            listed.latest = Some((look, now));
        }
    }

    /// A look from a while ago doesn't tell what the files say now.
    pub fn age(&mut self, now: DateTime<Utc>) {
        for listed in &mut self.0 {
            if let Some((_, at)) = listed.latest
                && (now < at || now - at > FRESH)
            {
                listed.latest = None;
            }
        }
    }

    /// `None` if the repo isn't listed; `Some(None)` before a look.
    pub fn of(&self, repo: &RepoName) -> Option<Option<&Shelf>> {
        let look = self.look_of(repo)?;
        Some(look.map(|look| &look.issues))
    }

    /// The same, for its goals.
    pub fn goals_of(&self, repo: &RepoName) -> Option<Option<&Ledger>> {
        let look = self.look_of(repo)?;
        Some(look.map(|look| &look.goals))
    }

    fn look_of(&self, repo: &RepoName) -> Option<Option<&Look>> {
        let listed = self.0.iter().find(|listed| listed.repo == *repo)?;
        Some(listed.latest.as_ref().map(|(look, _)| look))
    }
}
