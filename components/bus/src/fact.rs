use std::fmt;
use std::str::FromStr;

use attachment::Attachment;
use devices::{DeviceFact, DeviceId, DeviceName, TokenHash};
use issue::IssueNumber;
use serde::{Deserialize, Serialize};
use stainless_facts::Operation;

use crate::{
    BlockNews, CheckStep, Options, Part, PartAnswer, PartNo, Replies, RepoName, SendKey, WaitsOn,
};

/// One line of the log.
pub type Fact = stainless_facts::Fact<Subject, Value, Source>;

/// What a fact is about: the session that did something, or whose item the operator
/// dealt with, or the repo that the operator wrote to, or a device that may use the page
/// over the network. A session is a plain string in the log and the others are objects,
/// so lines from before repos read as sessions.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Subject {
    Session(SessionId),
    Repo { repo: RepoName },
    Device { device: DeviceId },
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
        /// The key of the session's send, if it gave one: none in lines from before keys.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<SendKey>,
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
        /// The answers it offers, if it is in one part; none in lines from before there
        /// were any.
        #[serde(default, skip_serializing_if = "Options::is_empty")]
        options: Options,
        /// Its parts, if it has several; read with `options` by [`Parts::read`](crate::Parts::read).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        parts: Vec<Part>,
        /// The key of the session's send, if it gave one: none in lines from before keys.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<SendKey>,
    },
    Document {
        id: MessageId,
        /// May be empty: the files speak for themselves.
        text: String,
        files: Files,
        /// An issue of the repo that the fact is about.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueNumber>,
        /// The key of the session's send, if it gave one: none in lines from before keys.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<SendKey>,
    },
    /// From the operator to the repo that the fact is about.
    Message {
        id: MessageId,
        text: String,
        /// An issue of the repo that the fact is about.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueNumber>,
        /// Whether Ludwig wants a reply to its message: it does in lines from before.
        #[serde(default, skip_serializing_if = "Replies::is_wanted")]
        replies: Replies,
    },
    /// The session can't go on, and why. Its repo is blocked until a session of it says
    /// [`Unblocked`](Self::Unblocked) or a status to the operator.
    Blocked {
        reason: String,
        /// An issue of the repo that the fact is about.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueNumber>,
        /// What it waits on: something else in lines from before it was said.
        #[serde(default, skip_serializing_if = "WaitsOn::is_something")]
        on: WaitsOn,
        /// The key of the session's send, if it gave one: none in lines from before keys.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<SendKey>,
    },
    /// The session goes on. With an issue, only a block about that issue ends.
    Unblocked {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueNumber>,
        /// The key of the session's send, if it gave one: none in lines from before keys.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<SendKey>,
    },
    /// The session has got a message to its repo.
    Taken { message: MessageId },
    /// From the operator, or from the session that the fact is about. Closes a question
    /// or a document; of a question in several parts, it answers the first.
    Reply {
        item: MessageId,
        text: String,
        /// The key of the session's send, if it gave one: none in lines from before keys.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<SendKey>,
    },
    /// From the operator: answers to some parts of a question in several. The question
    /// closes when every part is answered.
    Answered {
        item: MessageId,
        answers: Vec<PartAnswer>,
    },
    /// From the operator: a new text for his answer to a part of a question, which
    /// replaces the one before it. A question in one part has only the part 1. The
    /// session hears of it in `notice`, his message to its repo in the same append.
    Amended {
        item: MessageId,
        part: PartNo,
        text: String,
        notice: MessageId,
    },
    /// Closes a document without a reply.
    Read { document: MessageId },
    /// Puts an open item off, or takes it back.
    Later { item: MessageId, later: bool },
    /// The device that the fact is about may use the page over the network, with the key
    /// whose hash this is. The key itself is never stored.
    DevicePaired { name: DeviceName, hash: TokenHash },
    /// The device that the fact is about may no longer.
    DeviceRevoked,
    /// The session asked Ludwig to run one of its repo's commands, with exactly this argv,
    /// the program first. `standing` if it runs without the operator's yes: the list says
    /// so, and its tree, if it has one, is the one the operator last approved for it.
    /// `tree` is the git tree of the files that it runs on, if it runs on a checkout.
    RunAsked {
        id: ErrandId,
        repo: RepoName,
        name: String,
        argv: Vec<String>,
        standing: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tree: Option<String>,
    },
    /// The operator's yes or no to a run of the session's.
    RunAnswered { id: ErrandId, run: bool },
    /// How a run of the session's ended, from Ludwig itself.
    RunEnded { id: ErrandId, outcome: RunOutcome },
    /// From Ludwig itself: it stops this run of the repo that the fact is about, which
    /// doesn't respond, to start its session again with its conversation.
    Restarting { run: String },
    /// From Ludwig itself: how its restart of the repo ended; why it failed, if it did.
    Restarted {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failed: Option<String>,
    },
    /// From the operator: he starts or stops the session of the repo that the fact is
    /// about himself, which ends a restart of Ludwig's that hadn't ended.
    Overruled,
    /// From Ludwig itself: it told the coordinator this news of the block of the repo that
    /// the fact is about, which it tells once per block.
    BlockTold { news: BlockNews },
    /// From Ludwig itself: a step of its check `ping` of the repo that the fact is about.
    Check { ping: MessageId, step: CheckStep },
}

/// How a run that Ludwig began ended. Never its output, which stays in memory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", content = "v")]
pub enum RunOutcome {
    /// The command's own exit code.
    Exit(i32),
    /// It did not end within its time limit, and was stopped.
    TimedOut,
    /// What it printed held its secret, so none of it is given.
    Withheld,
    /// What it printed was cut, and its secret is too long to tell whether the cut split
    /// it, so none of it is given.
    Unchecked,
    /// It did not run, and why. Never the secret, nor its id.
    NotRun(String),
}

/// A run of a command with a secret: one small number series of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ErrandId(u32);

impl ErrandId {
    pub const FIRST: Self = Self(1);

    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

impl fmt::Display for ErrandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for ErrandId {
    type Err = std::num::ParseIntError;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        id.parse().map(Self)
    }
}

/// What a fact says about a device, for [`devices::Devices`] to fold; `None` for the rest.
pub fn device_fact(fact: &Fact) -> Option<DeviceFact> {
    let Subject::Device { device: id } = fact.entity() else {
        return None;
    };
    if fact.operation() != Operation::Assert {
        return None;
    }
    let id = *id;
    match fact.value() {
        Value::DevicePaired { name, hash } => Some(DeviceFact::Paired {
            id,
            name: name.clone(),
            hash: hash.clone(),
            at: *fact.timestamp(),
        }),
        Value::DeviceRevoked => Some(DeviceFact::Revoked { id }),
        _ => None,
    }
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
    /// Ludwig itself, such as how a run that it began ended.
    Ludwig,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bus;

    #[test]
    fn a_device_is_read_where_it_is_written_and_only_devices_fold_it() {
        let hash = "630dcd2966c4336691125448bbb25b4ff412a49c732db2c8abc1b8581bd710dd";
        let paired = format!(
            r#"[{{"device":1}},{{"t":"DevicePaired","v":{{"name":"Phone","hash":"{hash}"}}}},"2026-12-22T11:00:00Z","operator","Assert"]"#
        );
        let revoked =
            r#"[{"device":1},{"t":"DeviceRevoked"},"2026-12-22T11:05:00Z","operator","Assert"]"#;
        let facts: Vec<Fact> = [paired.as_str(), revoked]
            .map(|line| {
                let fact = Fact::from_line(line).unwrap();
                assert_eq!(fact.to_line().unwrap(), line);
                fact
            })
            .into();
        let id = "1".parse().unwrap();
        assert_eq!(
            facts.iter().map(device_fact).collect::<Vec<_>>(),
            [
                Some(DeviceFact::Paired {
                    id,
                    name: "Phone".to_owned().try_into().unwrap(),
                    hash: hash.to_owned().try_into().unwrap(),
                    at: "2026-12-22T11:00:00Z".parse().unwrap(),
                }),
                Some(DeviceFact::Revoked { id }),
            ]
        );
        let bus = Bus::replay(facts.clone());
        assert!(bus.repos().next().is_none());
        let again = device_fact(&facts[1]).unwrap();
        let fact = bus.of_device(again, "2026-12-22T11:05:00Z".parse().unwrap());
        assert_eq!(fact, facts[1]);
        assert_eq!(fact.source(), &Source::Operator);
    }

    #[test]
    fn a_run_is_read_where_it_is_written_and_the_bus_leaves_it_to_the_hub() {
        let lines = [
            r#"["session-m",{"t":"Place","v":{"dir":"/projects/mdma","repo":"mdma"}},"2026-12-22T14:00:00Z","started","Assert"]"#,
            r#"["session-m",{"t":"RunAsked","v":{"id":1,"repo":"mdma","name":"ci","argv":["/usr/bin/gh","run","view","42"],"standing":false}},"2026-12-22T14:00:00Z","started","Assert"]"#,
            r#"["session-m",{"t":"RunAsked","v":{"id":5,"repo":"mdma","name":"plan","argv":["/usr/bin/just","plan"],"standing":true,"tree":"4b825dc642cb6eb9a060e54bf8d69288fbee4904"}},"2026-12-22T14:00:00Z","started","Assert"]"#,
            r#"["session-m",{"t":"RunAnswered","v":{"id":1,"run":true}},"2026-12-22T14:01:00Z","operator","Assert"]"#,
            r#"["session-m",{"t":"RunEnded","v":{"id":1,"outcome":{"t":"Exit","v":0}}},"2026-12-22T14:01:00Z","ludwig","Assert"]"#,
            r#"["session-m",{"t":"RunEnded","v":{"id":2,"outcome":{"t":"NotRun","v":"no token"}}},"2026-12-22T14:02:00Z","ludwig","Assert"]"#,
            r#"["session-m",{"t":"RunEnded","v":{"id":3,"outcome":{"t":"Withheld"}}},"2026-12-22T14:02:00Z","ludwig","Assert"]"#,
            r#"["session-m",{"t":"RunEnded","v":{"id":4,"outcome":{"t":"Unchecked"}}},"2026-12-22T14:03:00Z","ludwig","Assert"]"#,
        ];
        let facts: Vec<Fact> = lines
            .map(|line| {
                let fact = Fact::from_line(line).unwrap();
                assert_eq!(fact.to_line().unwrap(), line);
                fact
            })
            .into();
        let bus = Bus::replay(facts.clone());
        let last = bus.last_seen(&"session-m".parse().unwrap());
        let asked = *facts[1].timestamp();
        assert_eq!(
            last,
            Some(asked),
            "only the session's own facts are signs of life"
        );
        assert_eq!(bus.repos().count(), 1);
    }
}
