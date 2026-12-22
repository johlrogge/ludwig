use std::fmt;
use std::str::FromStr;

use attachment::Attachment;
use issue::IssueNumber;
use serde::{Deserialize, Serialize};

use crate::{Options, RepoName};

/// One line of the log.
pub type Fact = stainless_facts::Fact<Subject, Value, Source>;

/// What a fact is about: the session that did something, or whose item the operator
/// dealt with, or the repo that the operator wrote to. A session is a plain string in
/// the log and a repo is an object, so lines from before repos read as sessions.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Subject {
    Session(SessionId),
    Repo { repo: RepoName },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", content = "v")]
pub enum Value {
    /// The directory the session works in, from before repos had names of their own.
    /// Still read, no longer written: the session is named after the directory.
    Directory(String),
    /// Where the session works.
    Place { dir: String, repo: RepoName },
    Status {
        id: MessageId,
        text: String,
        /// The repo it is for; without one it is for the operator.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<RepoName>,
        /// An issue of the repo that the fact is about.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueNumber>,
    },
    Question {
        id: MessageId,
        text: String,
        files: Vec<Attachment>,
        /// The repo it is for; without one it is for the operator.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<RepoName>,
        /// An issue of the repo that the fact is about.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueNumber>,
        /// The answers it offers; none in lines from before there were any.
        #[serde(default, skip_serializing_if = "Options::is_empty")]
        options: Options,
    },
    Document {
        id: MessageId,
        /// May be empty: the files speak for themselves.
        text: String,
        files: Files,
        /// An issue of the repo that the fact is about.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueNumber>,
    },
    /// From the operator to the repo that the fact is about.
    Message {
        id: MessageId,
        text: String,
        /// An issue of the repo that the fact is about.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueNumber>,
    },
    /// The session can't go on, and why. Its repo is blocked until a session of it says
    /// [`Unblocked`](Self::Unblocked) or a status to the operator.
    Blocked {
        reason: String,
        /// An issue of the repo that the fact is about.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueNumber>,
    },
    /// The session goes on. With an issue, only a block about that issue ends.
    Unblocked {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueNumber>,
    },
    /// The session has got a message to its repo.
    Taken { message: MessageId },
    /// From the operator, or from the session that the fact is about. Closes a question
    /// or a document.
    Reply { item: MessageId, text: String },
    /// Closes a document without a reply.
    Read { document: MessageId },
    /// Puts an open item off, or takes it back.
    Later { item: MessageId, later: bool },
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
    /// A session, by its own word: nothing proves which repo it is of.
    Session,
    /// A session that Ludwig started, through the door that only its repo has.
    Started,
    Operator,
}

/// A Claude Code session, by the id Claude Code gives it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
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

/// The session that a request says it comes from, and where it is working. A
/// [`Door`](crate::Door) decides whether to believe it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sender {
    pub id: SessionId,
    pub dir: String,
    /// The same for all the repo's worktrees and subdirectories.
    pub repo: RepoName,
}

/// A status, a question, a document or a message. One small number series, so a human can type them.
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
