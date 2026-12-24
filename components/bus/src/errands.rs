//! The facts of a run of a command with a secret, which the hub folds, and where a run
//! stands for the session that asked it.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    Bus, ErrandId, Fact, RepoName, RunOutcome, SessionId, Source, Speaker, Subject, Value,
};

/// Where a run stands, for the session that asked it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunResult {
    /// It waits for the operator, or runs.
    Open,
    /// It ran: its exit code and what it printed, its errors too. Given once.
    Done {
        exit: i32,
        #[serde(
            serialize_with = "attachment::to_base64",
            deserialize_with = "attachment::from_base64"
        )]
        output: Vec<u8>,
        /// Whether it printed more, which was dropped.
        truncated: bool,
    },
    /// It gave no output, and why.
    Failed(String),
}

/// A run that a session asks for, as it will run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub id: ErrandId,
    pub repo: RepoName,
    pub name: String,
    /// The program first.
    pub argv: Vec<String>,
    pub standing: bool,
    /// The git tree of the files that it runs on, if any.
    pub tree: Option<String>,
}

impl Bus {
    /// The facts that record that the speaker asked for a run, after where it is.
    pub fn run_asked(&self, speaker: &Speaker, asked: Asked, now: DateTime<Utc>) -> Vec<Fact> {
        let Asked {
            id,
            repo,
            name,
            argv,
            standing,
            tree,
        } = asked;
        let value = Value::RunAsked {
            id,
            repo,
            name,
            argv,
            standing,
            tree,
        };
        self.by_session(speaker, [value], now)
    }

    /// The fact that records the operator's yes or no to a run of `session`'s.
    pub fn run_answered(
        &self,
        session: &SessionId,
        id: ErrandId,
        run: bool,
        now: DateTime<Utc>,
    ) -> Fact {
        self.by_operator(session, Value::RunAnswered { id, run }, now)
    }

    /// The fact that records how a run of `session`'s ended.
    pub fn run_ended(
        &self,
        session: &SessionId,
        id: ErrandId,
        outcome: RunOutcome,
        now: DateTime<Utc>,
    ) -> Fact {
        let subject = Subject::Session(session.clone());
        let value = Value::RunEnded { id, outcome };
        self.fact(subject, value, now, Source::Ludwig)
    }
}
