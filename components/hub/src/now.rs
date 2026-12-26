//! What each repo does now, for the top of its deck: one fold of the hooks, the subagents
//! they count, the processor time of its run, the questions that its sessions wait on, and
//! whether a session runs. Never a fact: when the daemon restarts, what is known begins
//! again, and the processor time tells what works before any hook does.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;

use bus::view::show_time;
use bus::{RepoName, SessionId};
use chrono::{DateTime, TimeZone, Utc};
use runner::{Run, RunId};
use serde::Serialize;
use sessions::Doing;

use crate::decks::{Presence, Sources, presence};

/// What a repo does now, and how many of its questions wait for the operator: a question
/// is no state, as the repo may well work on while it waits for an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Now {
    #[serde(flatten)]
    pub doing: RepoNow,
    /// Its open questions to the operator, not those put off.
    pub questions: usize,
}

/// What a repo does now, the most pressing first, as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum RepoNow {
    /// A session of it is stuck until the operator does something in its terminal.
    Waiting {
        /// What for, in words to show after "waiting for you: ".
        #[serde(rename = "for")]
        what: String,
    },
    /// A session's own turn, its subagents, or what it runs, such as a build.
    Working {
        /// For how many whole minutes it has.
        minutes: i64,
        /// How many subagents of its sessions run.
        agents: usize,
        /// Only sessions that Ludwig neither started nor hears hooks from work, such as one
        /// opened by hand: what `claude agents` lists is all that tells of it.
        outside: bool,
    },
    Idle {
        /// When it became idle, ready to show.
        since: String,
    },
    NotRunning,
    /// Nothing has told yet, since Ludwig started.
    Unknown {
        /// When it began not to be known, ready to show.
        since: String,
    },
}

/// What a repo does, without the times that come from the folds before.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Signal {
    Waiting(String),
    Working {
        agents: usize,
        /// What makes it work.
        who: BTreeSet<Who>,
        outside: bool,
    },
    Idle,
    NotRunning,
    Unknown,
}

/// What makes a repo work: Ludwig's run of it, through its processor time or the hooks of
/// its sessions, or a session that no hook tells of.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Who {
    Session(SessionId),
    Run(RunId),
}

impl Signal {
    /// Whether it is the same state as `other`: what it waits for and how many subagents
    /// run may change within one. Work goes on only while something that worked works on:
    /// one session's work doesn't carry over to another's.
    fn same(&self, other: &Signal) -> bool {
        match (self, other) {
            (Signal::Working { who, .. }, Signal::Working { who: other, .. }) => {
                !who.is_disjoint(other)
            }
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }
}

/// What the repo does: stuck at a prompt, then working, idle, not running, and not known
/// only where nothing tells. A run that uses no processor time may still work, as thinking uses none:
/// only the hooks say idle.
fn signal(sources: &Sources, repo: &RepoName) -> Signal {
    let Sources {
        bus,
        runs,
        activities,
        now,
        ..
    } = sources;
    let doings = activities.doings(repo, bus, runs);
    let prompt = doings.iter().find_map(|(_, doing)| match doing {
        Doing::Waiting { what } => Some(what.clone()),
        Doing::Working | Doing::Idle => None,
    });
    if let Some(what) = prompt {
        return Signal::Waiting(what.unwrap_or_else(|| "something in its terminal".into()));
    }
    let with_agents = activities.agents(repo, runs);
    let agents = with_agents.iter().map(|(_, agents)| agents).sum();
    let working = doings.iter().filter(|(_, doing)| *doing == Doing::Working);
    let sessions = working
        .map(|(id, _)| id)
        .chain(with_agents.iter().map(|(id, _)| id));
    let sessions = sessions.map(|id| who_of(sources, repo, id));
    let run = runs.busy_run(repo, *now).cloned().map(Who::Run);
    let who: BTreeSet<Who> = sessions.chain(run).collect();
    if !who.is_empty() {
        let outside = who.iter().all(|who| match who {
            Who::Session(id) => bus.proven_repo(id) != Some(repo),
            Who::Run(_) => false,
        });
        return Signal::Working {
            agents,
            who,
            outside,
        };
    }
    if doings.iter().any(|(_, doing)| *doing == Doing::Idle) {
        return Signal::Idle;
    }
    match presence(sources, repo) {
        Presence::None => Signal::NotRunning,
        Presence::Runs | Presence::Unknown => Signal::Unknown,
    }
}

/// A session whose hooks report during Ludwig's run of the repo works as that run: its
/// turns and what the run uses are one work, which no turn's end or start breaks.
fn who_of(sources: &Sources, repo: &RepoName, id: &SessionId) -> Who {
    let Sources {
        runs, activities, ..
    } = sources;
    match runs.run_of(repo) {
        Ok(Some(Run::Running { id: run, .. })) if activities.reports(repo, id, runs) => {
            Who::Run(run.clone())
        }
        _ => Who::Session(id.clone()),
    }
}

/// What each repo did at the last fold, and since when.
#[derive(Default)]
pub struct Nows(BTreeMap<RepoName, (Signal, DateTime<Utc>)>);

impl Nows {
    /// Fold in what each of `repos` does at `sources.now`. A state that goes on keeps the
    /// time that it began; a repo that isn't among them is forgotten.
    pub fn fold<'a>(&mut self, sources: &Sources, repos: impl IntoIterator<Item = &'a RepoName>) {
        let mut before = std::mem::take(&mut self.0);
        for repo in repos {
            let now = signal(sources, repo);
            let since = match before.remove(repo) {
                Some((last, since)) if last.same(&now) => since,
                _ => sources.now,
            };
            self.0.insert(repo.clone(), (now, since));
        }
    }

    /// Whether the repo worked at the last fold.
    pub fn working(&self, repo: &RepoName) -> bool {
        matches!(self.0.get(repo), Some((Signal::Working { .. }, _)))
    }

    /// A repo that wasn't folded in isn't known since `now`.
    pub fn of<Z: TimeZone>(&self, repo: &RepoName, zone: &Z, now: DateTime<Utc>) -> RepoNow
    where
        Z::Offset: Display,
    {
        let unknown = (Signal::Unknown, now);
        let (signal, since) = self.0.get(repo).unwrap_or(&unknown);
        let at = || shown_at(*since, zone, now);
        match signal {
            Signal::Waiting(what) => RepoNow::Waiting { what: what.clone() },
            Signal::Working {
                agents, outside, ..
            } => RepoNow::Working {
                minutes: (now - *since).num_minutes().max(0),
                agents: *agents,
                outside: *outside,
            },
            Signal::Idle => RepoNow::Idle { since: at() },
            Signal::NotRunning => RepoNow::NotRunning,
            Signal::Unknown => RepoNow::Unknown { since: at() },
        }
    }
}

/// "19:04" on the day of `now`, and with the day before that.
fn shown_at<Z: TimeZone>(at: DateTime<Utc>, zone: &Z, now: DateTime<Utc>) -> String
where
    Z::Offset: Display,
{
    let (at_here, now_here) = (at.with_timezone(zone), now.with_timezone(zone));
    if at_here.date_naive() == now_here.date_naive() {
        at_here.format("%H:%M").to_string()
    } else {
        show_time(at, zone)
    }
}
