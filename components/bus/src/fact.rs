use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// One line of the log. Every fact is about a session: the one that spoke, or the one
/// whose question was answered.
pub type Fact = stainless_facts::Fact<SessionId, Value, Source>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", content = "v")]
pub enum Value {
    /// The directory the session works in.
    Directory(String),
    Status {
        id: MessageId,
        text: String,
    },
    Question {
        id: MessageId,
        text: String,
    },
    Answer {
        question: MessageId,
        text: String,
    },
}

/// Who a fact comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Session,
    Joakim,
}

/// A Claude Code session, by the id Claude Code gives it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SessionId(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a session id must not be empty")]
pub struct EmptySessionId;

impl TryFrom<String> for SessionId {
    type Error = EmptySessionId;

    fn try_from(id: String) -> Result<Self, EmptySessionId> {
        if id.trim().is_empty() {
            return Err(EmptySessionId);
        }
        Ok(Self(id))
    }
}

impl FromStr for SessionId {
    type Err = EmptySessionId;

    fn from_str(id: &str) -> Result<Self, EmptySessionId> {
        id.to_owned().try_into()
    }
}

impl From<SessionId> for String {
    fn from(id: SessionId) -> Self {
        id.0
    }
}

/// The session a message comes from, and where it is working.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sender {
    pub id: SessionId,
    pub dir: String,
}

/// A question or a status. One small number series, so a human can type them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MessageId(u32);

impl MessageId {
    pub(crate) const FIRST: Self = Self(1);

    pub(crate) fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for MessageId {
    type Err = std::num::ParseIntError;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        id.parse().map(Self)
    }
}
