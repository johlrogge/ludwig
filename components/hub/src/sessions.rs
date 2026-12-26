//! What is known of what the sessions do, from the looks so far and from what the hooks of
//! the sessions in a sandbox report, and with it the list of sessions that the page shows.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;

use bus::view::session_name;
use bus::{Bus, RepoName, SessionId};
use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use palette::Color;
use runner::Run;
use serde::Serialize;
use sessions::{Doing, Look, Missed, Reported, Running, SessionsError};

use crate::progress::DoingError;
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

/// A report of a session's hooks, as it came.
pub struct Report {
    pub reported: Reported,
    /// One more for each report that the session tried.
    pub sequence: u64,
    /// What the session counted as missed since it started.
    pub missed: Option<Missed>,
}

/// What a session's hooks reported last.
struct Told {
    /// Never [`Reported::Agent`]: those only change `agents`.
    reported: Reported,
    /// When `reported` came.
    at: DateTime<Utc>,
    /// The ids of its subagents that began and haven't ended.
    agents: BTreeSet<String>,
    /// When the latest report of any kind came.
    heard: DateTime<Utc>,
    /// The highest sequence that came.
    sequence: u64,
    /// The last time that reports didn't come.
    gap: Option<Gap>,
}

/// For how long reports must keep coming after a gap before it is no longer shown.
const MENDED: TimeDelta = TimeDelta::minutes(10);

/// Reports that didn't come.
#[derive(Clone, Copy)]
struct Gap {
    /// Those that didn't come since the line on the page began.
    missed: Missed,
    /// When the last of them was seen: when the report that revealed it came, or the
    /// session's own `since` for what it counted.
    at: DateTime<Utc>,
    /// The report that revealed it.
    sequence: u64,
}

impl Gap {
    /// Shown, unless it is [`MENDED`] before `now` and a report came after it.
    fn shown(&self, sequence: u64, now: DateTime<Utc>) -> bool {
        now - self.at < MENDED || sequence <= self.sequence
    }
}

/// The most subagents counted for one session: more is a session that misbehaves.
const MOST_AGENTS: usize = 64;

/// After how long without a report from its session, while its run is not busy, a subagent
/// that is counted is taken to have ended: its end may have been lost.
pub const AGENTS_UNHEARD: TimeDelta = TimeDelta::minutes(30);

/// The most sessions of one repo whose reports are kept: a client of the repo's own door
/// may claim any id.
pub const MOST_TOLD: usize = 32;

impl Told {
    fn activity(&self) -> Activity {
        match &self.reported {
            Reported::Started | Reported::Agent { .. } => Activity::Unknown { ran: true },
            Reported::Doing(doing) => Activity::Runs(doing.clone()),
            Reported::Ended => Activity::Ended,
        }
    }
}

/// What the session does after this report, since when, and which of its subagents run. A
/// subagent's report says only that the session runs, or that a prompt it waited at was
/// answered; an end that didn't begin is no end; when the session ends, so do they.
fn after(
    before: Option<&Told>,
    reported: Reported,
    at: DateTime<Utc>,
) -> (Reported, DateTime<Utc>, BTreeSet<String>) {
    let mut agents = before.map(|b| b.agents.clone()).unwrap_or_default();
    match reported {
        Reported::Agent { id, runs } => {
            if !runs {
                agents.remove(&id);
            } else if agents.len() < MOST_AGENTS {
                agents.insert(id);
            }
            let (reported, at) = match before {
                None => (Reported::Started, at),
                // Something went on after the prompt, so it was answered.
                Some(Told {
                    reported: Reported::Doing(Doing::Waiting { .. }),
                    ..
                }) => (Reported::Doing(Doing::Working), at),
                Some(before) => (before.reported.clone(), before.at),
            };
            (reported, at, agents)
        }
        Reported::Ended => (Reported::Ended, at, BTreeSet::new()),
        reported => (reported, at, agents),
    }
}

/// Whether a report counts: only while the run that it is of runs.
fn counts(runs: &Runs, repo: &RepoName, at: DateTime<Utc>) -> bool {
    matches!(runs.run_of(repo), Ok(Some(Run::Running { since, .. })) if at >= *since)
}

/// What didn't come before this report: from the first report that came, what the session
/// counted; after that, the reports skipped in the sequence. A report that the session
/// counted as missed because its reply was lost, and one that it sends twice, are no gap.
/// A gap while the last one is shown adds to it; after that one is no longer shown, it
/// begins a new one.
fn gap(before: Option<&Told>, report: &Report, at: DateTime<Utc>) -> Option<Gap> {
    let Some(before) = before else {
        return report.missed.map(|missed| Gap {
            missed,
            at: missed.since,
            sequence: report.sequence,
        });
    };
    let gap = report
        .sequence
        .saturating_sub(before.sequence)
        .saturating_sub(1);
    let Ok(gap) = u32::try_from(gap) else {
        return before.gap;
    };
    if gap == 0 {
        return before.gap;
    }
    let counted = report.missed.map_or(at, |missed| missed.since);
    let shown = before.gap.filter(|last| last.shown(before.sequence, at));
    let missed = match (shown, before.gap) {
        (Some(Gap { missed, .. }), _) => Missed {
            count: missed.count.saturating_add(gap),
            since: missed.since.min(counted),
        },
        (None, None) => Missed {
            count: gap,
            since: counted,
        },
        // The session's `since` is that of the first report that it missed: of a gap
        // before the one that is no longer shown.
        (None, Some(_)) => Missed {
            count: gap,
            since: at,
        },
    };
    Some(Gap {
        missed,
        at,
        sequence: report.sequence,
    })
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

    /// What a session's hooks report `at` this time.
    /// Refused for a session that is new to it, if [`MOST_TOLD`] of the repo's report.
    pub fn tell(
        &mut self,
        repo: &RepoName,
        id: &SessionId,
        report: Report,
        at: DateTime<Utc>,
    ) -> Result<(), DoingError> {
        let key = (repo.clone(), id.clone());
        let of_repo = self.told.keys().filter(|(of, _)| of == repo).count();
        if !self.told.contains_key(&key) && of_repo >= MOST_TOLD {
            return Err(DoingError::TooManySessions(MOST_TOLD));
        }
        let mut before = self.told.remove(&key);
        let gap = gap(before.as_ref(), &report, at);
        // A report that didn't come may have been a subagent's end.
        if let Some(before) = &mut before
            && report.sequence > before.sequence.saturating_add(1)
        {
            before.agents.clear();
        }
        let (reported, since, agents) = after(before.as_ref(), report.reported, at);
        let told = Told {
            gap,
            sequence: before.map_or(0, |b| b.sequence).max(report.sequence),
            reported,
            at: since,
            agents,
            heard: at,
        };
        self.told.insert(key, told);
        Ok(())
    }

    /// The latest report of the hooks of any session of the repo, during its run.
    pub fn last_heard(&self, repo: &RepoName, runs: &Runs) -> Option<DateTime<Utc>> {
        let told = self.told.iter().filter(|((of, _), _)| of == repo);
        let heard = told.map(|(_, told)| told.heard);
        heard.filter(|heard| counts(runs, repo, *heard)).max()
    }

    /// Whether the session's hooks report during its repo's run.
    pub fn reports(&self, repo: &RepoName, id: &SessionId, runs: &Runs) -> bool {
        let key = (repo.clone(), id.clone());
        let told = self.told.get(&key);
        told.is_some_and(|told| counts(runs, repo, told.heard))
    }

    /// Forget the subagents of each session that wasn't heard from for [`AGENTS_UNHEARD`]
    /// before `now`, unless its repo's run is busy.
    pub fn forget_lost_agents(&mut self, runs: &Runs, now: DateTime<Utc>) {
        let lost = self
            .told
            .iter_mut()
            .filter(|((repo, _), told)| now - told.heard > AGENTS_UNHEARD && !runs.busy(repo, now));
        lost.for_each(|(_, told)| told.agents.clear());
    }

    /// The reports of a run that ended are gone for good.
    pub fn keep_reports(&mut self, runs: &Runs) {
        self.told.retain(|(repo, _), told| match runs.run_of(repo) {
            Ok(Some(_)) => counts(runs, repo, told.at),
            // Not known yet, or not now.
            Ok(None) | Err(_) => true,
        });
    }

    /// "mdma: 3 reports missed since 14:02", for each session that hasn't ended, until
    /// reports have kept coming for [`MENDED`] after the last gap.
    pub fn missed<Z: TimeZone>(
        &self,
        bus: &Bus,
        runs: &Runs,
        zone: &Z,
        now: DateTime<Utc>,
    ) -> Vec<String>
    where
        Z::Offset: Display,
    {
        let missed = self.told.iter().filter_map(|((repo, id), told)| {
            let gap = told.gap.filter(|gap| gap.shown(told.sequence, now))?;
            let goes_on =
                counts(runs, repo, told.at) && self.activity(id, bus, runs) != Activity::Ended;
            goes_on.then_some((repo, gap.missed))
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

    /// How many subagents each of the repo's sessions has that run, as their hooks report
    /// while the run that they came during runs: only sessions that have some.
    pub(crate) fn agents(&self, repo: &RepoName, runs: &Runs) -> Vec<(SessionId, usize)> {
        let told = self.told.iter().filter(|((of, _), told)| {
            of == repo && counts(runs, repo, told.at) && !told.agents.is_empty()
        });
        told.map(|((_, id), told)| (id.clone(), told.agents.len()))
            .collect()
    }

    /// What each of the repo's sessions does that runs and is known to do something: those
    /// that the latest good look listed, those heard from, and those whose hooks report.
    pub(crate) fn doings(
        &self,
        repo: &RepoName,
        bus: &Bus,
        runs: &Runs,
    ) -> Vec<(SessionId, Doing)> {
        let listed = self
            .running
            .iter()
            .filter(|r| r.repo.as_ref() == Some(repo));
        let listed = listed.map(|r| &r.session.id);
        let told = self
            .told
            .keys()
            .filter(|(of, _)| of == repo)
            .map(|(_, id)| id);
        let ids: BTreeSet<_> = listed.chain(bus.sessions_of(repo)).chain(told).collect();
        let doing = ids
            .into_iter()
            .filter_map(|id| match self.activity(id, bus, runs) {
                Activity::Runs(doing) => Some((id.clone(), doing)),
                Activity::Ended | Activity::Unknown { .. } => None,
            });
        doing.collect()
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
