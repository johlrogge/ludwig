//! Which Claude Code sessions run now, also those that Ludwig didn't start, and what they
//! do. [`Watch`] looks, and [`Sessions`] is what knows: Claude Code itself.
//!
//! A session in a sandbox with a home of its own is not among them.

mod claude;
mod memory;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use bus::{RepoName, SessionId};

pub use claude::ClaudeCode;
pub use memory::MemorySessions;

/// What a session that runs does, the most pressing first.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Doing {
    /// It is stuck until the operator does something in its terminal.
    Waiting {
        /// `None` if that isn't told.
        what: Option<String>,
    },
    Working,
    Idle,
    /// It runs, but what it does isn't told in words that are known here.
    Unknown,
}

/// A session that runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: SessionId,
    pub dir: PathBuf,
    pub doing: Doing,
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
    /// `None` if it can't be told.
    pub repo: Option<RepoName>,
}

/// What runs, in an order that stays the same from one look to the next.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Look {
    pub running: Vec<Running>,
    pub unreadable: usize,
}

type RepoOf = dyn Fn(&Path) -> Option<RepoName> + Send + Sync;

/// Looks at what runs, again and again.
pub struct Watch {
    sessions: Box<dyn Sessions>,
    repo_of: Box<RepoOf>,
    /// The repos of the directories in the latest look: finding one runs git.
    repos: Mutex<BTreeMap<PathBuf, Option<RepoName>>>,
}

impl Watch {
    /// `repo_of` tells which repo a directory is in. It is asked once for as long as a
    /// session runs there.
    pub fn new(
        sessions: impl Sessions + 'static,
        repo_of: impl Fn(&Path) -> Option<RepoName> + Send + Sync + 'static,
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
        sessions.sort_by(|a, b| (&a.id, &a.doing, &a.dir).cmp(&(&b.id, &b.doing, &b.dir)));
        sessions.dedup_by(|next, first| next.id == first.id);
        sessions.sort_by(|a, b| (&a.dir, &a.id).cmp(&(&b.dir, &b.id)));
        let mut known = self.repos.lock().expect("a look at the sessions panicked");
        let mut repos = BTreeMap::new();
        for Session { dir, .. } in &sessions {
            if !repos.contains_key(dir) {
                let repo = known.remove(dir).unwrap_or_else(|| (self.repo_of)(dir));
                repos.insert(dir.clone(), repo);
            }
        }
        let running = sessions.into_iter().map(|session| Running {
            repo: repos[&session.dir].clone(),
            session,
        });
        let running = running.collect();
        *known = repos;
        Ok(Look {
            running,
            unreadable,
        })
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
            doing: Doing::Idle,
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
                dir.file_name()?.to_str()?.parse().ok()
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
        let watch = Watch::new(sessions.clone(), |_| None);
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
        let watch = Watch::new(sessions.clone(), |_| None);
        let idle = session("1", "/a");
        let waiting = Session {
            doing: Doing::Waiting { what: None },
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
    fn a_failed_look_is_an_error() {
        let sessions = MemorySessions::default();
        let watch = Watch::new(sessions.clone(), |_| None);
        sessions.fail(Some(SessionsError("no answer".into())));
        let error = watch.look().unwrap_err().to_string();
        assert_eq!(error, "cannot tell which sessions run: no answer");
        sessions.fail(None);
        assert_eq!(watch.look(), Ok(Look::default()));
    }
}
