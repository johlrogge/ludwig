//! Which Claude Code sessions run now, also those that Ludwig didn't start, and what they
//! do. [`Watch`] looks, and [`Sessions`] is what knows: Claude Code itself.
//!
//! A session in a sandbox with a home of its own is not among them.

mod claude;
pub mod hook;
mod memory;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use bus::{RepoName, SessionId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub use claude::ClaudeCode;
pub use memory::MemorySessions;

/// What a session that runs does, the most pressing first. The page gets it like this.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Doing {
    /// It is stuck until the operator does something in its terminal.
    Waiting {
        /// `None` if that isn't told.
        #[serde(rename = "for")]
        what: Option<String>,
    },
    Working,
    Idle,
}

/// What a session in a sandbox reports of itself, through Claude Code's hooks: Claude Code
/// outside can't see into a sandbox. Never a fact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reported {
    /// It began, or began again.
    Started,
    Doing(Doing),
    /// One of its subagents began, or ended: the main conversation may be idle while they
    /// work.
    Agent {
        /// Claude Code's id of the subagent.
        id: String,
        runs: bool,
    },
    Ended,
}

/// The reports of a session that didn't get through, as far as it knows: all since it
/// started. One whose reply was lost may have got through after all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Missed {
    pub count: u32,
    /// When the first of them was missed.
    pub since: DateTime<Utc>,
}

/// A session that runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: SessionId,
    pub dir: PathBuf,
    /// `None` if that isn't told in words that are known here.
    pub doing: Option<Doing>,
}

/// What a look found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listed {
    pub sessions: Vec<Session>,
    /// How many more run that can't be told apart, for want of an id or a directory.
    pub unreadable: usize,
}

/// Why it can't be told what runs, in words for the operator.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("cannot tell which sessions run: {0}")]
pub struct SessionsError(pub String);

pub trait Sessions: Send + Sync {
    /// Every session that runs. It may take seconds.
    fn list(&self) -> Result<Listed, SessionsError>;
}

/// A session that runs, with the repo it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub session: Session,
    /// `None` if it has no name, or git couldn't tell.
    pub repo: Option<RepoName>,
}

/// What runs, in an order that stays the same from one look to the next.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Look {
    pub running: Vec<Running>,
    pub unreadable: usize,
    /// Why the repo of a directory isn't known, for each one where git couldn't tell.
    pub problems: Vec<String>,
}

/// After how many looks to ask again for a repo that git couldn't tell.
const RETRY_AFTER: u32 = 12;

/// A directory that has no name that can be a repo's gives `None`, and stays that way.
type RepoOf = dyn Fn(&Path) -> Result<Option<RepoName>, String> + Send + Sync;

/// What is known of the repo that a directory is in.
#[derive(Clone)]
enum Found {
    Repo(Option<RepoName>),
    NotYet { why: String, looks: u32 },
}

/// Looks at what runs, again and again.
pub struct Watch {
    sessions: Box<dyn Sessions>,
    repo_of: Box<RepoOf>,
    /// The repos of the directories in the latest look: finding one runs git.
    repos: Mutex<BTreeMap<PathBuf, Found>>,
}

impl Watch {
    /// `repo_of` tells which repo a directory is in. Once it has, it isn't asked again for
    /// as long as a session runs there.
    pub fn new(
        sessions: impl Sessions + 'static,
        repo_of: impl Fn(&Path) -> Result<Option<RepoName>, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            sessions: Box::new(sessions),
            repo_of: Box::new(repo_of),
            repos: Mutex::default(),
        }
    }

    pub fn look(&self) -> Result<Look, SessionsError> {
        let Listed {
            mut sessions,
            unreadable,
        } = self.sessions.list()?;
        // A conversation that is open in two terminals is one session.
        sessions.sort_by(|a, b| {
            let order = |s: &Session| {
                (
                    s.id.clone(),
                    s.doing.is_none(),
                    s.doing.clone(),
                    s.dir.clone(),
                )
            };
            order(a).cmp(&order(b))
        });
        sessions.dedup_by(|next, first| next.id == first.id);
        sessions.sort_by(|a, b| (&a.dir, &a.id).cmp(&(&b.dir, &b.id)));
        let mut known = self.repos.lock().expect("a look at the sessions panicked");
        let mut repos = BTreeMap::new();
        for Session { dir, .. } in &sessions {
            if !repos.contains_key(dir) {
                let found = self.find(dir, known.remove(dir));
                repos.insert(dir.clone(), found);
            }
        }
        let running = sessions.into_iter().map(|session| Running {
            repo: match &repos[&session.dir] {
                Found::Repo(repo) => repo.clone(),
                Found::NotYet { .. } => None,
            },
            session,
        });
        let running = running.collect();
        let problems = repos.iter().filter_map(|(dir, found)| match found {
            Found::Repo(_) => None,
            Found::NotYet { why, .. } => Some(format!("{}: {why}", dir.display())),
        });
        let problems = problems.collect();
        *known = repos;
        Ok(Look {
            running,
            unreadable,
            problems,
        })
    }

    fn find(&self, dir: &Path, known: Option<Found>) -> Found {
        match known {
            Some(Found::NotYet { why, looks }) if looks < RETRY_AFTER => Found::NotYet {
                why,
                looks: looks + 1,
            },
            Some(Found::Repo(repo)) => Found::Repo(repo),
            Some(Found::NotYet { .. }) | None => match (self.repo_of)(dir) {
                Ok(repo) => Found::Repo(repo),
                Err(why) => Found::NotYet { why, looks: 1 },
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn listed(sessions: Vec<Session>) -> Listed {
        Listed {
            sessions,
            unreadable: 0,
        }
    }

    fn session(id: &str, dir: &str) -> Session {
        Session {
            id: id.parse().unwrap(),
            dir: dir.into(),
            doing: Some(Doing::Idle),
        }
    }

    #[test]
    fn a_repo_is_looked_up_once_for_as_long_as_a_session_runs_there() {
        let sessions = MemorySessions::default();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let watch = Watch::new(sessions.clone(), {
            let asked = asked.clone();
            move |dir| {
                asked.lock().unwrap().push(dir.to_owned());
                let name = dir.file_name().and_then(|name| name.to_str());
                Ok(name.map(|name| name.parse().unwrap()))
            }
        });
        let repos = || {
            let look = watch.look().unwrap().running;
            let repos = look
                .into_iter()
                .map(|r| r.repo.map(|name| name.to_string()));
            repos.collect::<Vec<_>>()
        };
        let a = || session("1", "/projects/a");
        let nameless = || session("2", "/");
        sessions.now_run(listed(vec![a(), session("3", "/projects/a"), nameless()]));
        for _ in 0..2 {
            assert_eq!(repos(), [None, Some("a".into()), Some("a".into())]);
        }
        assert_eq!(asked.lock().unwrap().len(), 2);
        sessions.now_run(listed(vec![nameless()]));
        assert_eq!(repos(), [None]);
        sessions.now_run(listed(vec![a(), nameless()]));
        assert_eq!(repos(), [None, Some("a".into())]);
        assert_eq!(asked.lock().unwrap().len(), 3, "it may be another repo now");
    }

    #[test]
    fn the_order_does_not_depend_on_who_lists_them() {
        let sessions = MemorySessions::default();
        let watch = Watch::new(sessions.clone(), |_| Ok(None));
        let [a, b, c] = [("2", "/a"), ("1", "/b"), ("3", "/b")].map(|(id, dir)| session(id, dir));
        sessions.now_run(listed(vec![a.clone(), b.clone(), c.clone()]));
        let look = watch.look();
        sessions.now_run(listed(vec![c, a, b]));
        assert_eq!(watch.look(), look);
        let ids = look.unwrap().running.into_iter().map(|r| r.session.id);
        assert_eq!(ids.map(String::from).collect::<Vec<_>>(), ["2", "1", "3"]);
    }

    #[test]
    fn a_session_that_is_listed_twice_is_one_and_what_it_waits_for_counts() {
        let sessions = MemorySessions::default();
        let watch = Watch::new(sessions.clone(), |_| Ok(None));
        let idle = session("1", "/a");
        let waiting = Session {
            doing: Some(Doing::Waiting { what: None }),
            ..session("1", "/b")
        };
        for both in [[&idle, &waiting], [&waiting, &idle]] {
            sessions.now_run(listed(both.map(Session::clone).into()));
            let look = watch.look().unwrap().running;
            let look: Vec<_> = look.into_iter().map(|r| r.session).collect();
            assert_eq!(look, std::slice::from_ref(&waiting));
        }
    }

    #[test]
    fn a_repo_that_git_could_not_tell_is_asked_for_again_but_not_at_every_look() {
        let sessions = MemorySessions::default();
        sessions.now_run(listed(vec![session("1", "/projects/a")]));
        let asked = Arc::new(Mutex::new(0));
        let watch = Watch::new(sessions, {
            let asked = asked.clone();
            move |_| {
                *asked.lock().unwrap() += 1;
                match *asked.lock().unwrap() {
                    1 => Err("no git".into()),
                    _ => Ok(Some("a".parse().unwrap())),
                }
            }
        });
        for _ in 0..RETRY_AFTER {
            let look = watch.look().unwrap();
            assert_eq!(look.running[0].repo, None);
            assert_eq!(look.problems, ["/projects/a: no git"]);
        }
        assert_eq!(*asked.lock().unwrap(), 1);
        for _ in 0..2 {
            let look = watch.look().unwrap();
            assert!(look.running[0].repo.is_some());
            assert_eq!(look.problems, [""; 0]);
        }
        assert_eq!(*asked.lock().unwrap(), 2);
    }

    #[test]
    fn a_failed_look_is_an_error() {
        let sessions = MemorySessions::default();
        let watch = Watch::new(sessions.clone(), |_| Ok(None));
        sessions.fail(Some(SessionsError("no answer".into())));
        let error = watch.look().unwrap_err().to_string();
        assert_eq!(error, "cannot tell which sessions run: no answer");
        sessions.fail(None);
        assert_eq!(watch.look(), Ok(Look::default()));
    }
}
