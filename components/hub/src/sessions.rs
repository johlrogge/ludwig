//! What is known of what the sessions do, from the looks so far, and with it the list of
//! sessions that the page shows.

use bus::view::session_name;
use bus::{Bus, SessionId};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sessions::{Doing, Look, Running, SessionsError};

/// A session that runs or was heard from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: SessionId,
    pub name: String,
    pub dir: String,
    /// `None` if it was never heard from.
    pub last_seen: Option<String>,
    pub status: Option<String>,
    pub waiting: usize,
    pub activity: Activity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Activity {
    Working,
    /// It is stuck until the operator does something in its terminal.
    Waiting {
        /// `None` if that isn't told.
        #[serde(rename = "for")]
        what: Option<String>,
    },
    Idle,
    Ended,
    /// Whether it runs, or what it does, can't be told now.
    Unknown,
}

#[derive(Default)]
pub struct Activities {
    /// What ran at the last look that succeeded.
    running: Vec<Running>,
    latest: Latest,
}

#[derive(Default)]
enum Latest {
    #[default]
    NoLook,
    Failed(SessionsError),
    Good {
        /// When it began: it doesn't tell of a session that was heard from after that.
        at: DateTime<Utc>,
        /// How many sessions run without telling which they are.
        unreadable: usize,
    },
}

impl Activities {
    /// Take in a look that began `at` this time.
    pub fn take_in(&mut self, look: Result<Look, SessionsError>, at: DateTime<Utc>) {
        self.latest = match look {
            Ok(Look {
                running,
                unreadable,
            }) => {
                self.running = running;
                Latest::Good { at, unreadable }
            }
            Err(error) => Latest::Failed(error),
        };
    }

    pub fn problem(&self) -> Option<String> {
        match &self.latest {
            Latest::Failed(error) => Some(error.to_string()),
            Latest::Good { unreadable, .. } if *unreadable > 0 => Some(format!(
                "cannot tell which sessions ended: claude lists {unreadable} without a \
                 usable id or directory"
            )),
            Latest::NoLook | Latest::Good { .. } => None,
        }
    }

    /// Those that run and those that were heard from: what ran at the last good look
    /// first, then in the order that `heard` has.
    pub fn with(&self, heard: Vec<bus::view::Session>, bus: &Bus) -> Vec<Session> {
        let (mut sessions, others): (Vec<_>, Vec<_>) = heard
            .into_iter()
            .map(|session| self.heard(session, bus))
            .partition(|session| self.running(&session.id).is_some());
        let silent = self.running.iter().filter(|running| {
            let id = &running.session.id;
            sessions.iter().all(|session| session.id != *id)
        });
        let silent: Vec<_> = silent.map(|running| self.silent(running, bus)).collect();
        sessions.extend(silent);
        sessions.extend(others);
        sessions
    }

    fn heard(&self, session: bus::view::Session, bus: &Bus) -> Session {
        Session {
            activity: self.activity(&session.id, bus),
            id: session.id,
            name: session.name,
            dir: session.dir,
            last_seen: Some(session.last_seen),
            status: session.status,
            waiting: session.waiting,
        }
    }

    /// A session that never spoke to Ludwig.
    fn silent(&self, running: &Running, bus: &Bus) -> Session {
        let dir = running.session.dir.display().to_string();
        Session {
            activity: self.activity(&running.session.id, bus),
            id: running.session.id.clone(),
            name: session_name(running.repo.as_ref(), &dir),
            dir,
            last_seen: None,
            status: None,
            waiting: 0,
        }
    }

    fn activity(&self, id: &SessionId, bus: &Bus) -> Activity {
        let Latest::Good { at, unreadable } = self.latest else {
            return Activity::Unknown;
        };
        let Some(running) = self.running(id) else {
            let spoke_since = bus.last_seen(id).is_some_and(|seen| seen >= at);
            return if spoke_since || unreadable > 0 {
                Activity::Unknown
            } else {
                Activity::Ended
            };
        };
        match &running.session.doing {
            Doing::Working => Activity::Working,
            Doing::Waiting { what } => Activity::Waiting { what: what.clone() },
            Doing::Idle => Activity::Idle,
            Doing::Unknown => Activity::Unknown,
        }
    }

    fn running(&self, id: &SessionId) -> Option<&Running> {
        self.running.iter().find(|r| r.session.id == *id)
    }
}
