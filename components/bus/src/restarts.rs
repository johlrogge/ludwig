//! The restarts that Ludwig makes by itself of a session that doesn't respond: a decision,
//! so a fact, which a daemon that starts again goes by. It stops the run first, and starts
//! the repo's session again with its conversation; a restart that never ended was cut off
//! between the two.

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
    /// `None` until it ended; then why it failed, if it did.
    pub ended: Option<Option<String>>,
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

    /// Ludwig's latest restart of the repo, if it ever made one.
    pub fn last_restart(&self, repo: &RepoName) -> Option<&Restart> {
        self.restarts.get(repo)
    }

    /// Only Ludwig restarts by itself.
    pub(crate) fn fold_restart(&mut self, repo: RepoName, value: Value, at: DateTime<Utc>) {
        match value {
            Value::Restarting { run } => {
                let restart = Restart {
                    at,
                    run,
                    ended: None,
                };
                self.restarts.insert(repo, restart);
            }
            Value::Restarted { failed } => {
                if let Some(restart) = self.restarts.get_mut(&repo) {
                    restart.ended.get_or_insert(failed);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_restart_and_how_it_ended_come_back_from_the_log() {
        let repo: RepoName = "utsikt".parse().unwrap();
        let at = |minute: u32| format!("2026-12-22T14:{minute:02}:00Z").parse().unwrap();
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
            ended: Some(Some("no".into())),
            ..cut_off
        };
        assert_eq!(replayed.last_restart(&repo), Some(&failed));
        let again = replayed.ludwig_restarted(repo.clone(), None, at(3));
        let mut once = replayed;
        once.apply(again);
        assert_eq!(once.last_restart(&repo), Some(&failed), "it ended once");
    }
}
