//! What each listed repo has to push, from the looks so far. Never facts: the repo's
//! `.git` is looked at again, and what a look found is kept in memory. Only the
//! directories on the operator's list are read, never one that a session names.

use std::path::PathBuf;

use ::pushes::{Line, RefsError, Seen};
use bus::RepoName;
use bus::view::Colors;
use palette::Color;
use runner::Runner;
use serde::Serialize;

/// What the last look at a repo found.
enum Looked {
    Unread,
    Read(Seen),
    Failed(RefsError),
}

struct Listed {
    repo: RepoName,
    /// Its directory, as the operator listed it: where the command pushes from.
    dir: PathBuf,
    looked: Looked,
    /// What the latest good look found, also after a look that failed or was given up:
    /// what was pushed is told against it.
    last_read: Option<Seen>,
}

/// One per listed repo, once the hub is given its refs; none before.
#[derive(Default)]
pub struct Pushes(Vec<Listed>);

/// A push that waits for the operator, as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Push {
    pub repo: RepoName,
    /// `None` for a repo that isn't listed.
    pub color: Option<Color>,
    /// "To push to origin: master +1, tag 0.69.1".
    pub text: Line,
    /// The command that pushes it, for him to run himself.
    pub command: Line,
    /// Where the push goes: the remote's url, without a password.
    pub url: Line,
    /// What the repo's `.git` sets that the push obeys, if anything.
    pub warning: Option<Line>,
}

/// What a look is to read of a repo: where it is, and what the last look found there.
pub struct ToLook {
    pub repo: RepoName,
    pub dir: PathBuf,
    pub last: Option<Seen>,
}

impl Pushes {
    /// Before the first look.
    pub fn new(runner: &Runner) -> Self {
        let listed = runner.repos().iter().map(|repo| Listed {
            repo: repo.name.clone(),
            dir: repo.dir.clone(),
            looked: Looked::Unread,
            last_read: None,
        });
        Self(listed.collect())
    }

    /// What to look at.
    pub fn to_look(&self) -> Vec<ToLook> {
        let to_look = self.0.iter().map(|listed| ToLook {
            repo: listed.repo.clone(),
            dir: listed.dir.clone(),
            last: listed.last_read.clone(),
        });
        to_look.collect()
    }

    /// Take in a look; what each repo pushed since the look before, as Ludwig tells it.
    pub fn take_in(
        &mut self,
        looks: Vec<(RepoName, Result<Seen, RefsError>)>,
    ) -> Vec<(RepoName, Line)> {
        let mut pushed = Vec::new();
        for (repo, look) in looks {
            let Some(listed) = self.0.iter_mut().find(|listed| listed.repo == repo) else {
                continue;
            };
            let looked = match look {
                Ok(seen) => {
                    let before = listed.last_read.replace(seen.clone());
                    let told = before.and_then(|before| seen.pushed_since(&before));
                    pushed.extend(told.map(|told| (repo.clone(), told)));
                    Looked::Read(seen)
                }
                Err(why) => Looked::Failed(why),
            };
            listed.looked = looked;
        }
        pushed
    }

    /// The look takes too long: what an earlier one found isn't shown as current, but
    /// what was pushed is still told against it.
    pub fn give_up(&mut self, why: RefsError) {
        for listed in &mut self.0 {
            listed.looked = Looked::Failed(why.clone());
        }
    }

    /// What a repo's deck says it has to push; nothing before a look, or after one that
    /// failed.
    pub fn of(&self, repo: &RepoName) -> Option<Line> {
        let listed = self.0.iter().find(|listed| listed.repo == *repo)?;
        match &listed.looked {
            Looked::Read(seen) => seen.deck(),
            Looked::Unread | Looked::Failed(_) => None,
        }
    }

    /// The pushes that wait for the operator, in the operator's order of the repos.
    pub fn waiting(&self, colors: &Colors) -> Vec<Push> {
        let waiting = self.0.iter().filter_map(|listed| {
            let Looked::Read(seen) = &listed.looked else {
                return None;
            };
            let item = seen.item(&listed.dir)?;
            Some(Push {
                repo: listed.repo.clone(),
                color: colors.get(&listed.repo).copied(),
                text: item.text,
                command: item.command,
                url: item.url,
                warning: item.warning,
            })
        });
        waiting.collect()
    }

    /// The repo's push that waits for the operator, if one does.
    pub fn waiting_of(&self, repo: &RepoName, colors: &Colors) -> Vec<Push> {
        let waiting = self.waiting(colors).into_iter();
        waiting.filter(|push| push.repo == *repo).collect()
    }

    /// What couldn't be looked at, and the names that Ludwig won't put in a command.
    pub fn problems(&self) -> impl Iterator<Item = String> + '_ {
        self.0.iter().filter_map(|listed| {
            let repo = &listed.repo;
            match &listed.looked {
                Looked::Unread => None,
                Looked::Failed(why) => Some(format!("cannot tell what {repo} has to push: {why}")),
                Looked::Read(seen) => {
                    let refused = seen.refused();
                    let names = refused.iter().map(|name| format!("{:?}", name.as_ref()));
                    (!refused.is_empty()).then(|| {
                        format!(
                            "cannot tell whether {repo} has pushed {}: names that Ludwig never \
                             puts in a command",
                            names.collect::<Vec<_>>().join(", ")
                        )
                    })
                }
            }
        })
    }
}
