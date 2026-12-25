//! The runs of listed commands with a secret that sessions ask for: one fold of their facts,
//! and what they printed, which is only ever in memory.
//!
//! A run is asked, then approved by the operator or by the list (standing), then it runs
//! and ends; or the operator refuses it, or it expires unanswered. Whether it expired is
//! told by the clock, never by a fact. A run that a daemon before this one began and never
//! ended is of unknown end: that daemon is gone, and with it the run.

use std::collections::BTreeMap;
use std::fmt::Display;

use bus::view::Colors;
use bus::view::show_time;
use bus::{ErrandId, Fact, RepoName, RunOutcome, SessionId, Source, Subject, Value};
use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use errand::Ran;
use palette::Color;
use serde::Serialize;
use stainless_facts::Operation;

/// How long the operator has to answer a run. At this age it is too late.
pub const ANSWER_WITHIN: TimeDelta = TimeDelta::minutes(30);

/// How long what a run printed is kept for its session to fetch.
pub const KEEP_OUTPUT: TimeDelta = TimeDelta::minutes(10);

/// How many runs a deck shows, the newest.
const RECENT: usize = 5;

#[derive(Default)]
pub struct Errands {
    runs: BTreeMap<ErrandId, Errand>,
    /// What the runs that exited printed, and when they ended, until it is fetched.
    outputs: BTreeMap<ErrandId, (Ran, DateTime<Utc>)>,
    /// Runs that ended without the end being recorded, and why it wasn't.
    lost: BTreeMap<ErrandId, String>,
    /// What changed in the files of runs that wait for the operator, since the tree he
    /// last approved.
    diffs: BTreeMap<ErrandId, RunDiff>,
}

pub struct Errand {
    pub session: SessionId,
    pub repo: RepoName,
    pub name: String,
    /// The program first: what runs, exactly.
    pub argv: Vec<String>,
    pub standing: bool,
    /// The git tree of the files that it runs on, if any.
    pub tree: Option<String>,
    pub asked: DateTime<Utc>,
    answer: Option<bool>,
    ended: Option<RunOutcome>,
    /// When this daemon began, if the run was asked of one before it: that one's end
    /// ended the run's wait too.
    before: Option<DateTime<Utc>>,
}

/// Where a run stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage<'a> {
    /// For the operator's answer.
    Waiting,
    Running,
    Ended(&'a RunOutcome),
    Refused,
    /// The operator didn't answer in time.
    Expired,
    /// A daemon before this one began it, or might have, and never said how it ended.
    Unknown,
    /// A daemon before this one had it wait for the operator, who never answered it.
    Unanswered,
    /// It ended, but that could not be recorded, and why.
    Lost(&'a str),
}

impl Errand {
    pub fn stage<'a>(&'a self, lost: Option<&'a str>, now: DateTime<Utc>) -> Stage<'a> {
        if let Some(outcome) = &self.ended {
            return Stage::Ended(outcome);
        }
        if let Some(why) = lost {
            return Stage::Lost(why);
        }
        let approved = self.standing || self.answer == Some(true);
        let waited = self.before.unwrap_or(now) - self.asked >= ANSWER_WITHIN;
        match (self.answer, approved, self.before.is_some()) {
            (Some(false), _, _) => Stage::Refused,
            (_, true, true) => Stage::Unknown,
            (_, true, false) => Stage::Running,
            _ if waited => Stage::Expired,
            (_, false, true) => Stage::Unanswered,
            _ => Stage::Waiting,
        }
    }
}

impl Errands {
    /// The runs as the log has them, each from a daemon before this one, which began `now`.
    pub fn replay<'a>(facts: impl IntoIterator<Item = &'a Fact>, now: DateTime<Utc>) -> Self {
        let mut errands = Self::default();
        facts.into_iter().for_each(|fact| errands.apply(fact));
        errands
            .runs
            .values_mut()
            .for_each(|run| run.before = Some(now));
        errands
    }

    pub fn apply(&mut self, fact: &Fact) {
        let Subject::Session(session) = fact.entity() else {
            return;
        };
        if fact.operation() != Operation::Assert {
            return;
        }
        match (fact.value(), fact.source()) {
            (
                Value::RunAsked {
                    id,
                    repo,
                    name,
                    argv,
                    standing,
                    tree,
                },
                Source::Started,
            ) => {
                let run = Errand {
                    session: session.clone(),
                    repo: repo.clone(),
                    name: name.clone(),
                    argv: argv.clone(),
                    standing: *standing,
                    tree: tree.clone(),
                    asked: *fact.timestamp(),
                    answer: None,
                    ended: None,
                    before: None,
                };
                self.runs.entry(*id).or_insert(run);
            }
            (Value::RunAnswered { id, run }, Source::Operator) => {
                if let Some(errand) = self.runs.get_mut(id) {
                    errand.answer.get_or_insert(*run);
                }
            }
            (Value::RunEnded { id, outcome }, Source::Ludwig) => {
                if let Some(errand) = self.runs.get_mut(id) {
                    errand.ended.get_or_insert_with(|| outcome.clone());
                }
            }
            _ => {}
        }
    }

    pub fn next_id(&self) -> ErrandId {
        let last = self.runs.keys().next_back();
        last.map_or(ErrandId::FIRST, |id| id.next())
    }

    pub fn get(&self, id: ErrandId) -> Option<&Errand> {
        self.runs.get(&id)
    }

    pub fn stage(&self, id: ErrandId, now: DateTime<Utc>) -> Option<Stage<'_>> {
        let lost = self.lost.get(&id).map(String::as_str);
        self.runs.get(&id).map(|run| run.stage(lost, now))
    }

    /// The tree that the operator last said yes to a run of the repo's command on, if he
    /// ever did.
    pub fn last_approved(&self, repo: &RepoName, name: &str) -> Option<&str> {
        let approved = self.runs.values().rev().find(|run| {
            run.repo == *repo && run.name == name && run.answer == Some(true) && run.tree.is_some()
        });
        approved.and_then(|run| run.tree.as_deref())
    }

    /// What changed in the files of a run that waits for the operator: shown on its card.
    pub fn show_diff(&mut self, id: ErrandId, diff: RunDiff) {
        self.diffs.insert(id, diff);
    }

    /// What changed in the files of a run that runs on a checkout, as its card shows it;
    /// `None` for a run that doesn't. One whose diff this daemon never worked out has
    /// nothing to approve.
    pub fn diff_of(&self, id: ErrandId) -> Option<RunDiff> {
        let tree = self.runs.get(&id)?.tree.as_deref()?;
        let shown = self.diffs.get(&id).cloned();
        Some(shown.unwrap_or_else(|| RunDiff::missing(tree)))
    }

    /// A run that was never asked after all has no diff.
    pub fn forget_diff(&mut self, id: ErrandId) {
        self.diffs.remove(&id);
    }

    /// The run of the repo that waits for the operator or runs, if one does.
    pub fn going(&self, repo: &RepoName, now: DateTime<Utc>) -> Option<ErrandId> {
        let mut of_repo = self.runs.iter().filter(|(_, run)| run.repo == *repo);
        let going = of_repo.find(|(id, _)| {
            let stage = self.stage(**id, now);
            matches!(stage, Some(Stage::Waiting | Stage::Running))
        });
        going.map(|(id, _)| *id)
    }

    /// What the run printed, kept for its session to fetch for a while.
    pub fn keep(&mut self, id: ErrandId, ran: Ran, now: DateTime<Utc>) {
        self.outputs.insert(id, (ran, now));
    }

    /// The run ended, but that could not be recorded.
    pub fn lose(&mut self, id: ErrandId, why: String) {
        self.lost.insert(id, why);
    }

    /// What the run printed, once: it is gone after.
    pub fn take_output(&mut self, id: ErrandId, now: DateTime<Utc>) -> Option<Ran> {
        self.age(now);
        self.outputs.remove(&id).map(|(ran, _)| ran)
    }

    /// How many runs' output is kept, for tests.
    #[cfg(test)]
    pub fn kept(&self) -> usize {
        self.outputs.len()
    }

    /// What was printed longer ago than [`KEEP_OUTPUT`] is dropped; so is what is from the
    /// future, printed before the clock was set back.
    /// So is the diff of a run that no longer waits for the operator.
    pub fn age(&mut self, now: DateTime<Utc>) {
        let fresh = |at: DateTime<Utc>| at <= now && now - at < KEEP_OUTPUT;
        self.outputs.retain(|_, (_, at)| fresh(*at));
        let waiting: Vec<ErrandId> = self
            .diffs
            .keys()
            .filter(|id| matches!(self.stage(**id, now), Some(Stage::Waiting)))
            .copied()
            .collect();
        self.diffs.retain(|id, _| waiting.contains(id));
    }

    /// The runs that wait for the operator, oldest first.
    pub fn cards<Z: TimeZone>(&self, colors: &Colors, zone: &Z, now: DateTime<Utc>) -> Vec<RunCard>
    where
        Z::Offset: Display,
    {
        let waiting = self
            .runs
            .iter()
            .filter(|(id, _)| matches!(self.stage(**id, now), Some(Stage::Waiting)));
        let card = |(id, run): (&ErrandId, &Errand)| RunCard {
            id: *id,
            repo: run.repo.clone(),
            name: run.name.clone(),
            argv: run.argv.clone(),
            at: show_time(run.asked, zone),
            until: show_time(run.asked + ANSWER_WITHIN, zone),
            color: colors.get(&run.repo).copied(),
            diff: self.diff_of(*id),
        };
        waiting.map(card).collect()
    }

    /// The repo's newest runs, newest first.
    pub fn recent<Z: TimeZone>(&self, repo: &RepoName, zone: &Z, now: DateTime<Utc>) -> Vec<RunLine>
    where
        Z::Offset: Display,
    {
        let of_repo = self.runs.iter().rev().filter(|(_, run)| run.repo == *repo);
        let line = |(id, run): (&ErrandId, &Errand)| RunLine {
            id: *id,
            name: run.name.clone(),
            argv: run.argv.clone(),
            at: show_time(run.asked, zone),
            stage: self.stage(*id, now).map_or(RunState::Unknown, RunState::of),
        };
        of_repo.take(RECENT).map(line).collect()
    }
}

/// A run that waits for the operator's yes or no: a question from Ludwig, for the repo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunCard {
    pub id: ErrandId,
    /// The repo whose session asked for it.
    pub repo: RepoName,
    /// The command's name on the operator's list.
    pub name: String,
    /// What runs, exactly, the program first: the slots are filled.
    pub argv: Vec<String>,
    pub at: String,
    /// The last moment it can be answered, ready to show.
    pub until: String,
    /// Its repo's; `None` for a repo that isn't listed.
    pub color: Option<Color>,
    /// What changed in the files that it runs on, if it runs on a checkout.
    pub diff: Option<RunDiff>,
}

/// What changed in the files that a run works on, since the tree that the operator last
/// approved for its command: git's diff, cut in size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunDiff {
    /// The tree that it runs on, shortened.
    pub tree: String,
    /// The tree that he approved, shortened; `None` if he never did, and the diff is all
    /// of the files.
    pub since: Option<String>,
    pub text: String,
    /// Whether there was more, which was cut.
    pub truncated: bool,
    /// What the operator should know beside the diff, if anything.
    pub note: Option<String>,
    /// Why he can't approve the tree, only refuse it: the diff can't be shown, or not
    /// whole.
    pub blocked: Option<String>,
}

impl RunDiff {
    /// What a run's card shows when there is no diff for it: nothing to approve.
    pub fn missing(tree: &str) -> Self {
        Self {
            tree: tree.chars().take(12).collect(),
            since: None,
            text: String::new(),
            truncated: false,
            note: None,
            blocked: Some("Ludwig can't show what changed".into()),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunLine {
    pub id: ErrandId,
    pub name: String,
    pub argv: Vec<String>,
    pub at: String,
    pub stage: RunState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum RunState {
    Waiting,
    Running,
    /// It ran, and exited so.
    Exited {
        exit: i32,
    },
    TimedOut,
    /// What it printed held its secret.
    Withheld,
    /// What it printed was cut, and couldn't be checked for the secret across the cut.
    Unchecked,
    NotRun {
        why: String,
    },
    Refused,
    Expired,
    /// Ludwig restarted before it ended.
    Unknown,
    /// Ludwig restarted before the operator answered it.
    Unanswered,
    /// It ended, but that could not be recorded.
    Lost {
        why: String,
    },
}

impl RunState {
    fn of(stage: Stage) -> Self {
        match stage {
            Stage::Waiting => Self::Waiting,
            Stage::Running => Self::Running,
            Stage::Ended(RunOutcome::Exit(exit)) => Self::Exited { exit: *exit },
            Stage::Ended(RunOutcome::TimedOut) => Self::TimedOut,
            Stage::Ended(RunOutcome::Withheld) => Self::Withheld,
            Stage::Ended(RunOutcome::Unchecked) => Self::Unchecked,
            Stage::Ended(RunOutcome::NotRun(why)) => Self::NotRun { why: why.clone() },
            Stage::Refused => Self::Refused,
            Stage::Expired => Self::Expired,
            Stage::Unknown => Self::Unknown,
            Stage::Unanswered => Self::Unanswered,
            Stage::Lost(why) => Self::Lost {
                why: why.to_owned(),
            },
        }
    }
}
