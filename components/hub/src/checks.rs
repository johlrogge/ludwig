//! Whether the sessions that Ludwig started still hear it. One that works without a hook
//! for long, or leaves a message to its repo untaken, gets a message from Ludwig itself that
//! wants a reply; one that doesn't take that in time is not responding, and is restarted
//! with its conversation, at most once an hour. Never a fact: the messages are, and what
//! the checks found begins again when the daemon restarts.

use std::collections::BTreeMap;
use std::fmt::Display;

use bus::view::show_time;
use bus::{MessageId, RepoName};
use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use runner::RunId;
use serde::Serialize;

/// How long a repo may work with no hook before Ludwig checks that it hears.
pub const SILENT: TimeDelta = TimeDelta::minutes(30);

/// How long a message to a repo may stay untaken before Ludwig checks.
pub const UNTAKEN: TimeDelta = TimeDelta::minutes(15);

/// How long a repo has to take Ludwig's check before it is not responding.
pub const ANSWER: TimeDelta = TimeDelta::minutes(10);

/// The least time between two restarts of a repo that Ludwig makes by itself.
pub const RESTARTS: TimeDelta = TimeDelta::hours(1);

/// What Ludwig asks a repo that may not hear it.
pub fn ping(id: MessageId) -> String {
    format!("Ludwig checks that you hear it: reply to this with `ludwig reply {id} ok`.")
}

/// What a repo is doing now, as the checks need it.
pub struct Seen {
    pub run: RunId,
    /// When the run started.
    pub since: DateTime<Utc>,
    /// Whether its deck says it works.
    pub working: bool,
    /// The latest report of its hooks during the run.
    pub heard: Option<DateTime<Utc>>,
    /// When the oldest message to it that is untaken was sent.
    pub untaken: Option<DateTime<Utc>>,
    /// When Ludwig last restarted it by itself, as the facts have it.
    pub restarted: Option<DateTime<Utc>>,
    /// Whether the operator has its session open in a terminal: then it is never
    /// restarted, nor while that can't be told.
    pub joined: Joined,
}

/// Whether the operator has a repo's session open in a terminal now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Joined {
    No,
    Yes,
    /// Why it can't be told.
    CannotTell(String),
}

impl Joined {
    pub fn of(joined: Result<bool, runner::UnitsError>) -> Self {
        match joined {
            Ok(false) => Joined::No,
            Ok(true) => Joined::Yes,
            Err(error) => Joined::CannotTell(error.to_string()),
        }
    }
}

/// What Ludwig does about a repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Check that it hears.
    Ping,
    /// It didn't take the check in time: tell the coordinator, and restart this run unless
    /// one was restarted less than [`RESTARTS`] ago, or the operator has it open.
    NotResponding { ping: MessageId, decided: Decided },
}

/// What Ludwig decided about a repo that is not responding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decided {
    Restart(RunId),
    /// It restarted it less than [`RESTARTS`] ago.
    NotAgain,
    /// The operator has it open in a terminal.
    Joined,
    /// Whether the operator has it open can't be told, and why.
    CannotTell(String),
}

/// What is known of the checks of each repo that Ludwig runs.
pub struct Checks {
    /// When the daemon began to see: silence before that tells nothing.
    opened: DateTime<Utc>,
    of: BTreeMap<RepoName, Check>,
    /// The latest check of each repo: silence before it was checked.
    pinged: BTreeMap<RepoName, DateTime<Utc>>,
}

/// A check that wasn't taken yet.
struct Check {
    run: RunId,
    ping: MessageId,
    at: DateTime<Utc>,
    unanswered: Option<(DateTime<Utc>, Restart)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Restart {
    Asked,
    Done(DateTime<Utc>),
    Failed(String),
    /// Not again: the last one was then.
    NotAgain(DateTime<Utc>),
    /// Not while the operator has it open in a terminal.
    Joined,
    /// Not while it can't be told whether he has, and why.
    CannotTell(String),
}

/// A repo that didn't take Ludwig's check in time, as its deck shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotResponding {
    /// Since when, ready to show.
    pub since: String,
    /// Ludwig's message that it didn't take.
    pub ping: MessageId,
    pub restart: RestartShown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum RestartShown {
    Restarting,
    /// With its conversation, at this time, ready to show.
    Restarted {
        at: String,
    },
    Failed {
        why: String,
    },
    /// Not again, as the last restart was less than an hour before, at this time.
    NotAgain {
        last: String,
    },
    /// Not while the operator has it open in a terminal.
    Joined,
    /// Not while it can't be told whether he has.
    CannotTell {
        why: String,
    },
}

impl Checks {
    pub fn new(opened: DateTime<Utc>) -> Self {
        Self {
            opened,
            of: BTreeMap::new(),
            pinged: BTreeMap::new(),
        }
    }

    /// What to do about a repo whose run Ludwig started, given what it does, at `now`;
    /// `taken` tells whether a message was taken.
    pub fn step(
        &mut self,
        repo: &RepoName,
        seen: &Seen,
        taken: impl Fn(MessageId) -> bool,
        now: DateTime<Utc>,
    ) -> Option<Step> {
        let goes_on = self.of.get(repo).map(|check| {
            match check.unanswered.as_ref().map(|(_, restart)| restart) {
                Some(Restart::Asked) => true,
                // Until a session of the new run is heard from, for a while.
                Some(Restart::Done(at)) => {
                    let heard = seen.heard.is_some_and(|heard| heard > *at);
                    !taken(check.ping) && !heard && now - *at < ANSWER
                }
                _ => check.run == seen.run && !taken(check.ping),
            }
        });
        match goes_on {
            Some(true) => return self.unanswered(repo, seen, now),
            Some(false) => {
                self.of.remove(repo);
            }
            None => {}
        }
        let base = [
            Some(seen.since),
            Some(self.opened),
            self.pinged.get(repo).copied(),
        ];
        let base = base.into_iter().flatten().max().unwrap_or(seen.since);
        let silent = seen.heard.map_or(base, |heard| heard.max(base));
        let quiet = seen.working && now - silent >= SILENT;
        let untaken = seen.untaken.is_some_and(|at| now - at.max(base) >= UNTAKEN);
        (quiet || untaken).then_some(Step::Ping)
    }

    /// A check that goes on is not responding once [`ANSWER`] has passed, once.
    fn unanswered(&mut self, repo: &RepoName, seen: &Seen, now: DateTime<Utc>) -> Option<Step> {
        let check = self.of.get_mut(repo)?;
        if check.unanswered.is_some() || now - check.at < ANSWER {
            return None;
        }
        let (restart, decided) = match (&seen.joined, seen.restarted) {
            (Joined::Yes, _) => (Restart::Joined, Decided::Joined),
            (Joined::CannotTell(why), _) => (
                Restart::CannotTell(why.clone()),
                Decided::CannotTell(why.clone()),
            ),
            (Joined::No, Some(last)) if now - last < RESTARTS => {
                (Restart::NotAgain(last), Decided::NotAgain)
            }
            (Joined::No, _) => (Restart::Asked, Decided::Restart(check.run.clone())),
        };
        check.unanswered = Some((now, restart));
        let ping = check.ping;
        Some(Step::NotResponding { ping, decided })
    }

    /// A repo that wasn't restarted, or whose restart failed, is restarted after all once
    /// [`RESTARTS`] have passed since the last restart and the operator doesn't have it
    /// open: the ping it didn't take, and the run to stop if it still runs.
    pub fn due_again(
        &mut self,
        repo: &RepoName,
        last: Option<DateTime<Utc>>,
        joined: &Joined,
        now: DateTime<Utc>,
    ) -> Option<(MessageId, RunId)> {
        let check = self.of.get_mut(repo)?;
        let (_, restart) = check.unanswered.as_mut()?;
        let waits = matches!(
            restart,
            Restart::NotAgain(_) | Restart::Failed(_) | Restart::Joined | Restart::CannotTell(_)
        );
        if !waits || *joined != Joined::No || last.is_some_and(|last| now - last < RESTARTS) {
            return None;
        }
        *restart = Restart::Asked;
        Some((check.ping, check.run.clone()))
    }

    /// Ludwig sent this check to the repo's run.
    pub fn pinged(&mut self, repo: &RepoName, run: RunId, ping: MessageId, now: DateTime<Utc>) {
        self.pinged.insert(repo.clone(), now);
        let check = Check {
            run,
            ping,
            at: now,
            unanswered: None,
        };
        self.of.insert(repo.clone(), check);
    }

    /// How the restart that was asked for went.
    pub fn restarted(&mut self, repo: &RepoName, outcome: Result<(), String>, now: DateTime<Utc>) {
        let unanswered = self.of.get_mut(repo).and_then(|c| c.unanswered.as_mut());
        if let Some((_, restart)) = unanswered {
            *restart = match outcome {
                Ok(()) => Restart::Done(now),
                Err(why) => Restart::Failed(why),
            };
        }
    }

    /// Forget the checks of the repos that don't run, but for a restart that goes on or
    /// failed: the deck still shows that.
    pub fn keep(&mut self, running: impl Fn(&RepoName) -> bool) {
        self.of.retain(|repo, check| {
            let restart = check.unanswered.as_ref().map(|(_, restart)| restart);
            let shown = matches!(restart, Some(Restart::Asked | Restart::Failed(_)));
            shown || running(repo)
        });
    }

    /// What the repo's deck shows, if it didn't take a check in time.
    pub fn shown<Z: TimeZone>(&self, repo: &RepoName, zone: &Z) -> Option<NotResponding>
    where
        Z::Offset: Display,
    {
        let check = self.of.get(repo)?;
        let (since, restart) = check.unanswered.as_ref()?;
        let show = |at| show_time(at, zone);
        let restart = match restart {
            Restart::Asked => RestartShown::Restarting,
            Restart::Done(at) => RestartShown::Restarted { at: show(*at) },
            Restart::Failed(why) => RestartShown::Failed { why: why.clone() },
            Restart::NotAgain(last) => RestartShown::NotAgain { last: show(*last) },
            Restart::Joined => RestartShown::Joined,
            Restart::CannotTell(why) => RestartShown::CannotTell { why: why.clone() },
        };
        Some(NotResponding {
            since: show(*since),
            ping: check.ping,
            restart,
        })
    }
}

/// What the coordinator is told when a repo is not responding.
pub fn not_responding(repo: &RepoName, ping: MessageId, decided: &Decided) -> String {
    let what = match decided {
        Decided::Restart(_) => "Ludwig restarts its session with its conversation.",
        Decided::NotAgain => {
            "Ludwig restarted its session less than an hour ago, so it doesn't again: see to it."
        }
        Decided::CannotTell(why) => {
            return format!(
                "{repo} is not responding: it didn't take Ludwig's message {ping} within 10 \
                 minutes. Ludwig can't tell whether the operator has its session open in a \
                 terminal ({why}), so it doesn't restart it: see to it."
            );
        }
        Decided::Joined => {
            "The operator has its session open in a terminal, so Ludwig doesn't restart it: \
             see to it."
        }
    };
    format!(
        "{repo} is not responding: it didn't take Ludwig's message {ping} within 10 minutes. {what}"
    )
}

/// What the coordinator is told when the restart was done, or not.
pub fn restart_told(repo: &RepoName, outcome: &Result<(), String>) -> String {
    match outcome {
        Ok(()) => format!("Ludwig restarted the session of {repo} with its conversation."),
        Err(why) => format!("Ludwig couldn't restart the session of {repo}: {why}"),
    }
}
