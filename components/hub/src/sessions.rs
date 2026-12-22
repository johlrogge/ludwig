//! What is known of what the sessions do, from the looks so far and from what the hooks of
//! the sessions in a sandbox report, and with it the list of sessions that the page shows.

use std::collections::BTreeMap;
use std::fmt::Display;

use bus::view::session_name;
use bus::{Bus, RepoName, SessionId};
use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use palette::Color;
use runner::Run;
use serde::Serialize;
use sessions::{Doing, Look, Missed, Reported, Running, SessionsError};

use crate::runs::{Runs, Stale};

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
    /// Its repo's; `None` for a repo that isn't listed or isn't known.
    pub color: Option<Color>,
    pub activity: Activity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Activity {
    Ended,
    /// Whether it runs, or what it does, can't be told now.
    Unknown {
        /// Whether it ran at the last look that succeeded.
        ran: bool,
    },
    #[serde(untagged)]
    Runs(Doing),
}

/// For how long a look tells what is so now.
const FRESH: TimeDelta = TimeDelta::seconds(10);

#[derive(Default)]
pub struct Activities {
    /// What ran at the last look that succeeded.
    running: Vec<Running>,
    latest: Latest,
    /// What the hooks of each session in a sandbox reported last, by repo and session.
    told: BTreeMap<(RepoName, SessionId), Told>,
}

/// What a session's hooks reported last.
struct Told {
    reported: Reported,
    at: DateTime<Utc>,
    /// All reports that didn't get through, until the session ends.
    missed: Option<Missed>,
}

impl Told {
    fn activity(&self) -> Activity {
        match &self.reported {
            Reported::Started => Activity::Unknown { ran: true },
            Reported::Doing(doing) => Activity::Runs(doing.clone()),
            Reported::Ended => Activity::Ended,
        }
    }
}

/// Whether a report counts: only while the run that it is of runs.
fn counts(runs: &Runs, repo: &RepoName, at: DateTime<Utc>) -> bool {
    matches!(runs.run_of(repo), Ok(Some(Run::Running { since, .. })) if at >= *since)
}

/// Both, as one: how many, since the first.
fn add(before: Option<Missed>, now: Option<Missed>) -> Option<Missed> {
    match (before, now) {
        (Some(a), Some(b)) => Some(Missed {
            count: a.count.saturating_add(b.count),
            since: a.since.min(b.since),
        }),
        (one, other) => one.or(other),
    }
}

#[derive(Default)]
enum Latest {
    /// Nobody has looked, or not lately.
    #[default]
    NoLook,
    Failed(SessionsError),
    Good {
        /// When it began: it doesn't tell of a session that was heard from after that.
        at: DateTime<Utc>,
        /// How many sessions run without telling which they are.
        unreadable: usize,
        /// What else went wrong.
        problems: Vec<String>,
    },
}

impl Activities {
    /// Take in a look that began `at` this time.
    pub fn take_in(&mut self, look: Result<Look, SessionsError>, at: DateTime<Utc>) {
        self.latest = match look {
            Ok(Look {
                running,
                unreadable,
                problems,
            }) => {
                self.running = running;
                Latest::Good {
                    at,
                    unreadable,
                    problems,
                }
            }
            Err(error) => Latest::Failed(error),
        };
    }

    /// What a session's hooks report `at` this time, with the reports that didn't get
    /// through before.
    pub fn tell(
        &mut self,
        repo: &RepoName,
        id: &SessionId,
        reported: Reported,
        missed: Option<Missed>,
        at: DateTime<Utc>,
    ) {
        let key = (repo.clone(), id.clone());
        let before = self.told.remove(&key).and_then(|told| told.missed);
        let missed = add(before, missed);
        let told = Told {
            reported,
            at,
            missed,
        };
        self.told.insert(key, told);
    }

    /// The reports of a run that ended are gone for good.
    pub fn keep_reports(&mut self, runs: &Runs) {
        self.told.retain(|(repo, _), told| match runs.run_of(repo) {
            Ok(Some(_)) => counts(runs, repo, told.at),
            // Not known yet, or not now.
            Ok(None) | Err(_) => true,
        });
    }

    /// "mdma: 3 reports missed since 14:02", for each session that hasn't ended.
    pub fn missed<Z: TimeZone>(&self, bus: &Bus, runs: &Runs, zone: &Z) -> Vec<String>
    where
        Z::Offset: Display,
    {
        let missed = self.told.iter().filter_map(|((repo, id), told)| {
            let missed = told.missed?;
            let goes_on =
                counts(runs, repo, told.at) && self.activity(id, bus, runs) != Activity::Ended;
            goes_on.then_some((repo, missed))
        });
        let line = |(repo, Missed { count, since }): (&RepoName, Missed)| {
            let reports = if count == 1 { "report" } else { "reports" };
            let since = since.with_timezone(zone).format("%H:%M");
            format!("{repo}: {count} {reports} missed since {since}")
        };
        missed.map(line).collect()
    }

    /// A look from a while ago doesn't tell what a session does now.
    pub fn age(&mut self, now: DateTime<Utc>) {
        if let Latest::Good { at, .. } = self.latest
            && (now < at || now - at > FRESH)
        {
            self.latest = Latest::NoLook;
        }
    }

    pub fn problems(&self) -> Vec<String> {
        match &self.latest {
            Latest::NoLook => Vec::new(),
            Latest::Failed(error) => vec![error.to_string()],
            Latest::Good {
                unreadable,
                problems,
                ..
            } => {
                let unnamed = (*unreadable > 0).then(|| {
                    format!(
                        "cannot tell which sessions ended: claude lists {unreadable} without \
                         a usable id or directory"
                    )
                });
                unnamed
                    .into_iter()
                    .chain(problems.iter().cloned())
                    .collect()
            }
        }
    }

    /// Those that run and those that were heard from: what ran at the last good look
    /// first, then in the order that `heard` has.
    pub fn with(&self, heard: Vec<bus::view::Session>, bus: &Bus, runs: &Runs) -> Vec<Session> {
        let (mut sessions, others): (Vec<_>, Vec<_>) = heard
            .into_iter()
            .map(|session| self.heard(session, bus, runs))
            .partition(|session| self.running(&session.id).is_some());
        let silent = self.running.iter().filter(|running| {
            let id = &running.session.id;
            sessions.iter().all(|session| session.id != *id)
        });
        let silent = silent.map(|running| self.silent(running, bus, runs));
        let silent: Vec<_> = silent.collect();
        sessions.extend(silent);
        sessions.extend(others);
        sessions
    }

    fn heard(&self, session: bus::view::Session, bus: &Bus, runs: &Runs) -> Session {
        Session {
            activity: self.activity(&session.id, bus, runs),
            id: session.id,
            name: session.name,
            dir: session.dir,
            last_seen: Some(session.last_seen),
            status: session.status,
            waiting: session.waiting,
            color: session.color,
        }
    }

    /// A session that never spoke to Ludwig.
    fn silent(&self, running: &Running, bus: &Bus, runs: &Runs) -> Session {
        let dir = running.session.dir.display().to_string();
        Session {
            activity: self.activity(&running.session.id, bus, runs),
            id: running.session.id.clone(),
            name: session_name(running.repo.as_ref(), &dir),
            dir,
            last_seen: None,
            status: None,
            waiting: 0,
            color: running
                .repo
                .as_ref()
                .and_then(|repo| runs.colors.get(repo))
                .copied(),
        }
    }

    /// Whether a session of the repo runs; `None` if that can't be told from a good look.
    pub fn runs_in(&self, repo: &RepoName, bus: &Bus, runs: &Runs) -> Option<bool> {
        let Latest::Good { unreadable, .. } = self.latest else {
            return None;
        };
        let listed = self
            .running
            .iter()
            .filter(|r| r.repo.as_ref() == Some(repo));
        let ids = listed.map(|r| &r.session.id).chain(bus.sessions_of(repo));
        // One that runs without telling which it is may be of the repo.
        let mut ended = unreadable == 0;
        for id in ids {
            match self.activity(id, bus, runs) {
                Activity::Runs(_) => return Some(true),
                Activity::Unknown { .. } => ended = false,
                Activity::Ended => {}
            }
        }
        ended.then_some(false)
    }

    /// Whichever is newer: what the latest good look found the session doing, or what its
    /// hooks reported of it while its run runs.
    pub(crate) fn activity(&self, id: &SessionId, bus: &Bus, runs: &Runs) -> Activity {
        self.newest(id, bus, runs).1
    }

    /// When the newest of the look and the report found the session idle.
    pub(crate) fn idle_since(
        &self,
        id: &SessionId,
        bus: &Bus,
        runs: &Runs,
    ) -> Option<DateTime<Utc>> {
        let (at, activity) = self.newest(id, bus, runs);
        at.filter(|_| activity == Activity::Runs(Doing::Idle))
    }

    /// What the session does, and when that was seen: `None` if no look listed it and no
    /// report of it counts.
    fn newest(&self, id: &SessionId, bus: &Bus, runs: &Runs) -> (Option<DateTime<Utc>>, Activity) {
        let looked_at = match self.latest {
            Latest::Good { at, .. } if self.running(id).is_some() => Some(at),
            _ => None,
        };
        let told = self
            .told
            .iter()
            .filter(|((repo, of), told)| of == id && counts(runs, repo, told.at));
        match told.map(|(_, told)| told).max_by_key(|told| told.at) {
            Some(told) if looked_at.is_none_or(|at| told.at > at) => {
                (Some(told.at), told.activity())
            }
            _ => (looked_at, self.looked(id, bus, runs)),
        }
    }

    /// A session that came through its repo's own door since that repo's run started in a
    /// sandbox may well run: Claude Code can't see into a sandbox. While what runs for the
    /// repo can't be told, neither can whether the session ended.
    fn looked(&self, id: &SessionId, bus: &Bus, runs: &Runs) -> Activity {
        let running = self.running(id);
        let unknown = Activity::Unknown {
            ran: running.is_some(),
        };
        let Latest::Good { at, unreadable, .. } = self.latest else {
            return unknown;
        };
        match running {
            Some(running) => running
                .session
                .doing
                .clone()
                .map_or(unknown, Activity::Runs),
            None if unreadable > 0 => unknown,
            None if bus.last_seen(id).is_some_and(|seen| seen >= at) => unknown,
            None => match bus.proven_repo(id).map(|repo| runs.run_of(repo)) {
                Some(Err(Stale)) => unknown,
                Some(Ok(Some(Run::Running {
                    isolated: true,
                    since,
                    ..
                }))) if bus.last_seen(id).is_some_and(|seen| seen >= *since) => {
                    Activity::Unknown { ran: true }
                }
                _ => Activity::Ended,
            },
        }
    }

    fn running(&self, id: &SessionId) -> Option<&Running> {
        self.running.iter().find(|r| r.session.id == *id)
    }
}
