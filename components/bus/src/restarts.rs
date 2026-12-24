//! The restarts that Ludwig makes by itself of a session that doesn't respond: a decision,
//! so a fact, which a daemon that starts again goes by. It stops the run first, and starts
//! the repo's session again with its conversation; a restart that never ended was cut off
//! between the two, unless the operator started or stopped the session himself since.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{Bus, Fact, RepoName, Source, Subject, Value};

/// Ludwig's latest restart of a repo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restart {
    /// When Ludwig decided on it.
    pub at: DateTime<Utc>,
    /// The id of the run that it stops.
    pub run: String,
    /// When and how it ended, if it did.
    pub ended: Option<(DateTime<Utc>, Ended)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ended {
    /// The session was started again.
    Started,
    /// Why it wasn't.
    Failed(String),
    /// The operator started or stopped the session himself.
    Overruled,
}

impl Restart {
    /// Whether it was decided on and hasn't ended.
    pub fn goes_on(&self) -> bool {
        self.ended.is_none()
    }
}

impl Bus {
    /// The facts that record that Ludwig stops this run of the repo to start it again.
    pub fn ludwig_restarts(&self, repo: RepoName, run: String, now: DateTime<Utc>) -> Vec<Fact> {
        let value = Value::Restarting { run };
        vec![self.fact(Subject::Repo { repo }, value, now, Source::Ludwig)]
    }

    /// The facts that record how Ludwig's restart of the repo ended: why it failed, if it did.
    pub fn ludwig_restarted(
        &self,
        repo: RepoName,
        failed: Option<String>,
        now: DateTime<Utc>,
    ) -> Vec<Fact> {
        let value = Value::Restarted { failed };
        vec![self.fact(Subject::Repo { repo }, value, now, Source::Ludwig)]
    }

    /// The facts that record that the operator starts or stops the repo's session himself,
    /// which ends a restart of Ludwig's that goes on; none if none does.
    pub fn operator_runs(&self, repo: &RepoName, now: DateTime<Utc>) -> Vec<Fact> {
        if !self.last_restart(repo).is_some_and(Restart::goes_on) {
            return Vec::new();
        }
        let subject = Subject::Repo { repo: repo.clone() };
        vec![self.fact(subject, Value::Overruled, now, Source::Operator)]
    }

    /// Ludwig's latest restart of the repo, if it ever made one.
    pub fn last_restart(&self, repo: &RepoName) -> Option<&Restart> {
        self.restarts.get(repo)
    }

    /// Only Ludwig restarts by itself, and only the operator overrules it.
    pub(crate) fn fold_restart(
        &mut self,
        repo: RepoName,
        value: Value,
        at: DateTime<Utc>,
        source: Source,
    ) {
        let ended = match (value, source) {
            (Value::Restarting { run }, Source::Ludwig) => {
                let restart = Restart {
                    at,
                    run,
                    ended: None,
                };
                self.restarts.insert(repo, restart);
                return;
            }
            (Value::Restarted { failed: None }, Source::Ludwig) => Ended::Started,
            (Value::Restarted { failed: Some(why) }, Source::Ludwig) => Ended::Failed(why),
            (Value::Overruled, Source::Operator) => Ended::Overruled,
            _ => return,
        };
        if let Some(restart) = self.restarts.get_mut(&repo) {
            restart.ended.get_or_insert((at, ended));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minute: u32) -> DateTime<Utc> {
        format!("2026-12-22T14:{minute:02}:00Z").parse().unwrap()
    }

    #[test]
    fn the_latest_restart_and_how_it_ended_come_back_from_the_log() {
        let repo: RepoName = "utsikt".parse().unwrap();
        let mut bus = Bus::default();
        assert_eq!(bus.last_restart(&repo), None);
        let asked = bus.ludwig_restarts(repo.clone(), "run-1".into(), at(1));
        assert_eq!(asked[0].source(), &Source::Ludwig);
        bus.apply(asked.clone());
        let cut_off = Restart {
            at: at(1),
            run: "run-1".into(),
            ended: None,
        };
        assert_eq!(bus.last_restart(&repo), Some(&cut_off));
        let ended = bus.ludwig_restarted(repo.clone(), Some("no".into()), at(2));
        let lines: Vec<_> = asked
            .iter()
            .chain(&ended)
            .map(|f| f.to_line().unwrap())
            .collect();
        let replayed = Bus::replay(lines.iter().map(|line| Fact::from_line(line).unwrap()));
        let failed = Restart {
            ended: Some((at(2), Ended::Failed("no".into()))),
            ..cut_off
        };
        assert_eq!(replayed.last_restart(&repo), Some(&failed));
        let again = replayed.ludwig_restarted(repo.clone(), None, at(3));
        let mut once = replayed;
        once.apply(again);
        assert_eq!(once.last_restart(&repo), Some(&failed), "it ended once");
        assert_eq!(once.operator_runs(&repo, at(4)), [], "nothing to overrule");
    }

    #[test]
    fn the_operator_who_starts_or_stops_the_session_ends_a_restart() {
        let repo: RepoName = "utsikt".parse().unwrap();
        let mut bus = Bus::default();
        bus.apply(bus.ludwig_restarts(repo.clone(), "run-1".into(), at(1)));
        let overruled = bus.operator_runs(&repo, at(2));
        assert_eq!(overruled[0].source(), &Source::Operator);
        bus.apply(overruled);
        let ended = bus.last_restart(&repo).unwrap().ended.clone();
        assert_eq!(ended, Some((at(2), Ended::Overruled)));
        let mut forged = Bus::default();
        forged.apply(forged.ludwig_restarts(repo.clone(), "run-1".into(), at(1)));
        let subject = Subject::Repo { repo: repo.clone() };
        forged.apply([forged.fact(subject, Value::Overruled, at(2), Source::Ludwig)]);
        assert!(
            forged.last_restart(&repo).unwrap().goes_on(),
            "only the operator"
        );
    }
}
