//! What is known of the issues, the goals and the roadmaps of the listed repos, from the
//! looks so far.
//! Their files are a source, not facts: only directories on the operator's list are read,
//! never one that a session names.

use std::path::PathBuf;

use bus::RepoName;
use chrono::{DateTime, TimeDelta, Utc};
use goals::Ledger;
use issue::Shelf;
use roadmap::Plan;
use runner::Runner;

use crate::goal_tree::{self, Goals};
use crate::roadmap_tree::{self, Roadmap, Tied};

/// For how long a look tells what the files say now.
const FRESH: TimeDelta = TimeDelta::seconds(10);

pub struct Shelves(Vec<Listed>);

struct Listed {
    repo: RepoName,
    /// Its root, where `issues`, `tests` and `ROADMAP.md` are.
    dir: PathBuf,
    /// The latest look, and when it began; `None` before the first, or after a while.
    latest: Option<(Look, DateTime<Utc>)>,
}

/// What one look at a repo found: its issues, and its goals and roadmap as the deck shows
/// them. These are folded once, when the look is made, and the ledger and plan they come
/// from are dropped: only the bounded folds stay.
pub struct Look {
    pub issues: Shelf,
    pub goals: Goals,
    pub roadmap: Roadmap<Tied>,
}

impl Look {
    pub fn of(issues: Shelf, ledger: Ledger, plan: Plan) -> Self {
        let goals = goal_tree::fold(&ledger, &issues);
        let roadmap = roadmap_tree::fold(&plan, &issues);
        Self {
            issues,
            goals,
            roadmap,
        }
    }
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
                goals: Goals::Bad {
                    problem: format!("goals: {why}"),
                },
                roadmap: Roadmap::Bad {
                    problem: format!("roadmap: {why}"),
                },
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
    pub fn goals_of(&self, repo: &RepoName) -> Option<Option<&Goals>> {
        let look = self.look_of(repo)?;
        Some(look.map(|look| &look.goals))
    }

    /// The same, for its roadmap.
    pub fn roadmap_of(&self, repo: &RepoName) -> Option<Option<&Roadmap<Tied>>> {
        let look = self.look_of(repo)?;
        Some(look.map(|look| &look.roadmap))
    }

    fn look_of(&self, repo: &RepoName) -> Option<Option<&Look>> {
        let listed = self.0.iter().find(|listed| listed.repo == *repo)?;
        Some(listed.latest.as_ref().map(|(look, _)| look))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use repos::{Bytes, Repo};
    use runner::MemoryUnits;

    #[test]
    fn the_goals_are_folded_once_per_look_and_kept_not_refolded() {
        let at: DateTime<Utc> = "2026-12-21T11:03:00Z".parse().unwrap();
        let repo = Repo {
            name: "ludwig".parse().unwrap(),
            dir: "/projects/ludwig".into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color: None,
            commands: Default::default(),
        };
        let name = repo.name.clone();
        let mut shelves = Shelves::new(&Runner::new(vec![repo], MemoryUnits::new(move || at)));
        let look = Look::of(
            Shelf::NoDir,
            Ledger::Bad("tests/x.goals: y".into()),
            Plan::NoFile,
        );
        shelves.take_in(vec![(name.clone(), look)], at);
        let first = shelves.goals_of(&name).flatten().unwrap();
        let problem = "tests/x.goals: y".into();
        assert_eq!(*first, Goals::Bad { problem });
        let again = shelves.goals_of(&name).flatten().unwrap();
        assert!(std::ptr::eq(first, again), "the same fold, not another");
    }
}
