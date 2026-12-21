use std::fmt;
use std::str::FromStr;

use attachment::Attachment;
use serde::{Deserialize, Serialize};

/// One line of the log. Every fact is about a session: the one that spoke, or the one
/// whose item the operator dealt with.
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
        files: Vec<Attachment>,
    },
    Document {
        id: MessageId,
        /// May be empty: the files speak for themselves.
        text: String,
        files: Files,
    },
    /// Closes a question or a document.
    Reply {
        item: MessageId,
        text: String,
    },
    /// Closes a document without a reply.
    Read {
        document: MessageId,
    },
    /// Puts an open item off, or takes it back.
    Later {
        item: MessageId,
        later: bool,
    },
}

/// The files of a document: at least one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Attachment>", into = "Vec<Attachment>")]
pub struct Files(Vec<Attachment>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a document needs at least one file")]
pub struct NoFiles;

impl Files {
    pub fn as_slice(&self) -> &[Attachment] {
        &self.0
    }
}

impl TryFrom<Vec<Attachment>> for Files {
    type Error = NoFiles;

    fn try_from(files: Vec<Attachment>) -> Result<Self, NoFiles> {
        if files.is_empty() {
            return Err(NoFiles);
        }
        Ok(Self(files))
    }
}

impl From<Files> for Vec<Attachment> {
    fn from(files: Files) -> Self {
        files.0
    }
}

/// Who a fact comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Session,
    Operator,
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

/// A status, a question or a document. One small number series, so a human can type them.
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
