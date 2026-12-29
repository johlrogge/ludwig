//! What Ludwig remembers: sessions, their messages and the operator's replies.
//!
//! The facts are in [`fact`], [`Bus`] is their one fold, and [`view`] derives what
//! the page shows. Nothing here reads a clock or does I/O.

mod amend;
mod blocks;
mod door;
mod errands;
mod fact;
mod once;
mod options;
mod parts;
mod pings;
mod repo;
mod repo_messages;
mod restarts;
pub mod text;
mod threads;
pub mod view;

use std::collections::BTreeMap;

use attachment::Attachment;
use chrono::{DateTime, TimeZone, Utc};
use issue::IssueNumber;
use serde::{Deserialize, Serialize};
use stainless_facts::Operation;

pub use blocks::{Awaited, AwaitedKind, Awaiting, Block, BlockNews, WaitsOn};
pub use door::{Door, Speaker};
pub use errands::{Asked, RunResult};
pub use fact::{
    EmptySessionId, ErrandId, Fact, Files, MessageId, NoFiles, RunOutcome, Sender, SessionId,
    Source, Subject, Value, device_fact,
};
pub use once::{BadSendKey, KEY_BYTES, Once, Recorded, SendKey};
pub use options::{BadOptions, LONGEST_OPTION, MOST_OPTIONS, Options};
use parts::Answers;
pub use parts::{
    Ask, BadParts, Filled, GivenPart, LONGEST_ANSWER, LONGEST_PART, MOST_PARTS, OpenPart, Part,
    PartAnswer, PartNo, Parts,
};
pub use pings::{CheckStep, FollowUp, OtherWord, Ping, Said};
pub use repo::{BadRepoName, RepoName};
use repo_messages::{Author, Origin, RepoMessage, RepoReply};
pub use repo_messages::{Incoming, Replies, Wants};
pub use restarts::{Ended, Restart};
pub use threads::{Thread, Threads};
use view::View;

/// Why a message, or what the operator did with one, was not accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("the text is empty")]
    EmptyText,
    #[error(transparent)]
    NoFiles(#[from] NoFiles),
    #[error(transparent)]
    BadOptions(#[from] BadOptions),
    #[error(transparent)]
    BadParts(#[from] BadParts),
    #[error("{item} has no part {part}")]
    UnknownPart { item: MessageId, part: PartNo },
    #[error("{0} is a question in parts: answer each part in its own box")]
    InParts(MessageId),
    #[error("part {part} of {item} is already answered")]
    PartAnswered { item: MessageId, part: PartNo },
    #[error("there is no question or document {0}")]
    UnknownItem(MessageId),
    #[error("{0} is already closed")]
    AlreadyClosed(MessageId),
    #[error("{0} is a question: only a reply closes it")]
    NotADocument(MessageId),
    #[error("there is no message {0}")]
    UnknownMessage(MessageId),
    #[error("{item} is not for {repo}")]
    NotFor { item: MessageId, repo: RepoName },
    #[error("{0} was already taken by another session")]
    AlreadyTaken(MessageId),
    #[error("{0} is not a question, so it takes no answer")]
    NotAQuestion(MessageId),
    #[error("{0} is the operator's own message: only the repo that gets it can reply")]
    OwnMessage(MessageId),
    #[error("{0} is for a repo, so the operator can't put it off or mark it as read")]
    ForARepo(MessageId),
    #[error("{0} has no such file")]
    UnknownFile(MessageId),
    #[error(
        "this socket is only for the repo {door}, so it takes nothing in the name of the repo \
         {claimed}"
    )]
    AnotherRepo { door: RepoName, claimed: RepoName },
    #[error("this session id is known from {known}, so it can't speak for the repo {door}")]
    AnothersSession { door: RepoName, known: String },
    #[error("only the operator starts, stops and looks at sessions, so the repo {0} can't")]
    OperatorOnly(RepoName),
    #[error("{item} is not from the repo {repo}, so its answer isn't for it")]
    NotFrom { item: MessageId, repo: RepoName },
    #[error(
        "the repo {repo} is not blocked on {issue}; `ludwig unblocked` without --issue ends its \
         block"
    )]
    NotBlockedOn { repo: RepoName, issue: IssueNumber },
    #[error("{item} is neither from nor to the repo {repo}, so its files aren't for it")]
    NotAParty { item: MessageId, repo: RepoName },
    #[error("part {part} of {item} has no answer yet, so there is none to amend")]
    NotAnswered { item: MessageId, part: PartNo },
    #[error("the answer to part {part} of {item} is that text already")]
    SameAnswer { item: MessageId, part: PartNo },
    #[error("{0} is a document: only the answers to questions can be amended")]
    AmendsNoDocument(MessageId),
    #[error(
        "{0} is between repos, or to one: only the answers to questions to the operator can be amended"
    )]
    AmendsOnlyOwn(MessageId),
    #[error("it isn't known which repo asked {0}, so no amendment can reach it")]
    UnknownAsker(MessageId),
    #[error("this send's key was already used for another kind of send, so nothing was done")]
    KeyUsed,
    #[error(transparent)]
    BadKey(#[from] BadSendKey),
}

/// Where an item stands, for the session that sent it. Closed is the operator's doing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// `later` if the operator put it off.
    Open { later: bool },
    /// Without a reply if it is a document that was only marked as read.
    Closed {
        reply: Option<String>,
        /// Whether the operator amended his answer: `reply` is the latest text.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        amended: bool,
    },
    /// A question in several parts, of which the operator answered some or all.
    Parts {
        /// In the order of the parts.
        given: Vec<GivenPart>,
        open: Vec<OpenPart>,
        /// `later` if the operator put it off.
        later: bool,
    },
    /// By a session of the repo that the question was for, not by the operator.
    Answered {
        by: RepoName,
        /// Whether that is proven, and not only what the session says.
        proven: bool,
        reply: String,
    },
}

/// The fold of every fact. Methods that return facts only decide what to record; the
/// state changes when those facts are [applied](Self::apply), after they are stored.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Bus {
    /// Least recently heard from first.
    sessions: Vec<Session>,
    /// Least recently heard from first.
    repos: Vec<RepoName>,
    /// What is for the operator.
    messages: BTreeMap<MessageId, Message>,
    /// What is for a repo. The ids are from the same series.
    repo_messages: BTreeMap<MessageId, RepoMessage>,
    /// Ludwig's latest restart of each repo that it restarted by itself.
    restarts: BTreeMap<RepoName, Restart>,
    /// Statuses and closed items, in the order they became so.
    history: Vec<MessageId>,
    /// The repos that can't go on.
    blocks: BTreeMap<RepoName, Block>,
    /// Ludwig's checks that a repo hears it.
    pings: pings::Pings,
    /// What each session's sends with a key recorded.
    sent: BTreeMap<(SessionId, SendKey), Recorded>,
    latest: Option<DateTime<Utc>>,
}

#[derive(Debug, PartialEq, Eq)]
struct Session {
    id: SessionId,
    place: Place,
    /// The repo whose own door it came through, if it ever did.
    proven: Option<RepoName>,
    last_seen: DateTime<Utc>,
}

impl Session {
    /// The proven one, or else what it says itself.
    fn known_repo(&self) -> Option<&RepoName> {
        self.proven.as_ref().or(self.place.repo.as_ref())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Place {
    dir: String,
    /// `None` if all we have is a directory from an old fact. That may be a worktree or a
    /// subdirectory, so it names the session but no repo.
    repo: Option<RepoName>,
}

#[derive(Debug, PartialEq, Eq)]
struct Message {
    session: SessionId,
    /// Where the session worked when it sent the message, if that is known.
    repo: Option<RepoName>,
    /// Whether that is proven, and not only what the session says.
    proven: bool,
    at: DateTime<Utc>,
    text: String,
    kind: Kind,
    /// An issue of the repo it is from.
    issue: Option<IssueNumber>,
    /// When the operator last put it off, if he did and hasn't taken it back.
    put_off: Option<DateTime<Utc>>,
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Status,
    Question {
        files: Vec<Attachment>,
        asked: Answers,
    },
    Document {
        files: Files,
        /// Closed without a reply when it was only marked as read.
        state: State<Option<String>>,
    },
}

/// How far an item has come; `R` is what it is closed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State<R> {
    Open { later: bool },
    Closed { at: DateTime<Utc>, reply: R },
}

impl<R> State<R> {
    const NEW: Self = Self::Open { later: false };

    /// Without what it was closed with.
    fn bare(&self) -> State<()> {
        match self {
            Self::Open { later } => State::Open { later: *later },
            Self::Closed { at, .. } => State::Closed { at: *at, reply: () },
        }
    }

    /// Does nothing to a closed item.
    fn put_off(&mut self, put_off: bool) {
        if let Self::Open { later } = self {
            *later = put_off;
        }
    }

    /// Whether it was open.
    fn close(&mut self, at: DateTime<Utc>, reply: R) -> bool {
        let open = matches!(self, Self::Open { .. });
        if open {
            *self = Self::Closed { at, reply };
        }
        open
    }
}

impl Kind {
    /// The state of a question or a document; a status has none.
    fn state(&self) -> Option<State<()>> {
        match self {
            Self::Status => None,
            Self::Question { asked, .. } => Some(asked.state()),
            Self::Document { state, .. } => Some(state.bare()),
        }
    }

    /// The reply that closed a document, or the answer to a question in one part. The
    /// answers to a question in parts are by part.
    fn reply(&self) -> Option<&str> {
        match self {
            Self::Document {
                state: State::Closed { reply, .. },
                ..
            } => reply.as_deref(),
            Self::Question { asked, .. } if !asked.parts().in_parts() => {
                asked.given(PartNo::FIRST).map(|given| given.text.as_str())
            }
            Self::Status | Self::Question { .. } | Self::Document { .. } => None,
        }
    }

    /// Whether it is a question in parts.
    fn in_parts(&self) -> bool {
        self.asked().is_some_and(|asked| asked.parts().in_parts())
    }

    /// What a question asks, and what was answered; anything else asks nothing.
    fn asked(&self) -> Option<&Answers> {
        match self {
            Self::Question { asked, .. } => Some(asked),
            Self::Status | Self::Document { .. } => None,
        }
    }

    fn files(&self) -> &[Attachment] {
        match self {
            Self::Status => &[],
            Self::Question { files, .. } => files,
            Self::Document { files, .. } => files.as_slice(),
        }
    }
}

impl Bus {
    pub fn replay(facts: impl IntoIterator<Item = Fact>) -> Self {
        let mut bus = Self::default();
        bus.apply(facts);
        bus
    }

    /// Fold facts in. The methods below never produce a fact that doesn't fit the
    /// state, such as a reply without its item; one is skipped here.
    pub fn apply(&mut self, facts: impl IntoIterator<Item = Fact>) {
        for fact in facts {
            let (subject, value, at, source, operation) = fact.into_parts();
            self.latest = self.latest.max(Some(at));
            if operation != Operation::Assert {
                continue;
            }
            match subject {
                Subject::Session(session) => self.assert(session, value, at, source),
                Subject::Repo { repo } => self.assert_of_repo(repo, value, at, source),
                // Folded by `devices::Devices`, through `device_fact`.
                Subject::Device { .. } => {}
            }
        }
    }

    fn assert_of_repo(&mut self, repo: RepoName, value: Value, at: DateTime<Utc>, source: Source) {
        if matches!(
            value,
            Value::Restarting { .. } | Value::Restarted { .. } | Value::Overruled
        ) {
            self.fold_restart(repo, value, at, source);
            return;
        }
        if let Value::BlockTold { news } = value {
            self.fold_block_told(&repo, news);
            return;
        }
        if let Value::Check { ping, step } = value {
            self.fold_check(repo, ping, step, source);
            return;
        }
        if let Value::Message {
            id,
            text,
            issue,
            replies,
        } = value
        {
            let from = match source {
                Source::Ludwig => Author::Ludwig,
                Source::Operator | Source::Session | Source::Started => Author::Operator,
            };
            let message = RepoMessage::new(from, repo, at, text, issue);
            let message = RepoMessage { replies, ..message };
            self.repo_messages.insert(id, message);
        }
    }

    fn assert(&mut self, session: SessionId, value: Value, at: DateTime<Utc>, source: Source) {
        // What the operator does with a session's item is no sign of life from it.
        let proven = source == Source::Started;
        let repo = match source {
            Source::Operator | Source::Ludwig => None,
            Source::Session | Source::Started => {
                self.fold_sent(&session, &value);
                self.heard_from(&session, place_of(&value), proven, at)
            }
        };
        self.fold_block(repo.as_ref(), proven, &value, at);
        let message = |session, repo, text, kind, issue| Message {
            session,
            repo,
            proven,
            at,
            text,
            kind,
            issue,
            put_off: None,
        };
        match value {
            // Folded in above.
            Value::Directory(_) | Value::Place { .. } => {}
            Value::Status {
                id,
                text,
                to: None,
                issue,
                key: _,
            } => {
                let message = message(session, repo, text, Kind::Status, issue);
                self.messages.insert(id, message);
                self.history.push(id);
            }
            Value::Question {
                id,
                text,
                files,
                to: None,
                issue,
                options,
                parts,
                key: _,
            } => {
                let asked = Answers::new(Parts::read(options, parts));
                let kind = Kind::Question { files, asked };
                let message = message(session, repo, text, kind, issue);
                self.messages.insert(id, message);
            }
            Value::Status {
                id,
                text,
                to: Some(to),
                issue,
                key: _,
            } => {
                if let Some(from) = author(session, repo, proven, false) {
                    let message = RepoMessage::new(from, to, at, text, issue);
                    self.repo_messages.insert(id, message);
                }
            }
            Value::Question {
                id,
                text,
                files,
                to: Some(to),
                issue,
                // `Bus::ask` refuses them; the log is read as written.
                options: _,
                parts: _,
                key: _,
            } => {
                if let Some(from) = author(session, repo, proven, true) {
                    let message = RepoMessage::new(from, to, at, text, issue);
                    let message = RepoMessage { files, ..message };
                    self.repo_messages.insert(id, message);
                }
            }
            Value::Document {
                id,
                text,
                files,
                issue,
                key: _,
            } => {
                let state = State::NEW;
                let kind = Kind::Document { files, state };
                let message = message(session, repo, text, kind, issue);
                self.messages.insert(id, message);
            }
            Value::Taken { message } => {
                if let Some(message) = self.repo_messages.get_mut(&message) {
                    message.taken_by.get_or_insert(session);
                }
            }
            Value::Reply { item, text, .. } if self.repo_messages.contains_key(&item) => {
                // A session without a repo can't have replied, and must not pass for the
                // operator.
                let from = match (source, repo) {
                    (Source::Operator | Source::Ludwig, _) => None,
                    (Source::Session | Source::Started, Some(repo)) => {
                        Some(Origin { repo, proven })
                    }
                    (Source::Session | Source::Started, None) => return,
                };
                if let Some(message) = self.repo_messages.get_mut(&item) {
                    let reply = RepoReply { from, at, text };
                    message.reply.get_or_insert(reply);
                }
            }
            Value::Reply { item, text, .. } => self.close(item, |kind| match kind {
                Kind::Status => false,
                Kind::Question { asked, .. } => asked.give([(PartNo::FIRST, text)], at),
                Kind::Document { state, .. } => state.close(at, Some(text)),
            }),
            Value::Answered { item, answers } => self.close(item, |kind| match kind {
                Kind::Status | Kind::Document { .. } => false,
                Kind::Question { asked, .. } => {
                    asked.give(answers.into_iter().map(|a| (a.part, a.text)), at)
                }
            }),
            Value::Amended {
                item,
                part,
                text,
                notice,
            } if source == Source::Operator => {
                if let Some(Kind::Question { asked, .. }) =
                    self.messages.get_mut(&item).map(|m| &mut m.kind)
                {
                    asked.amend(part, text, at, notice);
                }
            }
            // Only the operator amends his answers.
            Value::Amended { .. } => {}
            Value::Read { document } => self.close(document, |kind| match kind {
                Kind::Status | Kind::Question { .. } => false,
                Kind::Document { state, .. } => state.close(at, None),
            }),
            Value::Later { item, later } => {
                if let Some(message) = self.messages.get_mut(&item) {
                    message.put_off = later.then_some(at);
                    match &mut message.kind {
                        Kind::Question { asked, .. } => asked.put_off(later),
                        Kind::Document { state, .. } => state.put_off(later),
                        Kind::Status => {}
                    }
                }
            }
            // Folded in above.
            Value::Message { .. } | Value::Blocked { .. } | Value::Unblocked { .. } => {}
            // Only ever about a device.
            Value::DevicePaired { .. } | Value::DeviceRevoked => {}
            // Folded by the hub.
            Value::RunAsked { .. } | Value::RunAnswered { .. } | Value::RunEnded { .. } => {}
            // Only of a repo.
            Value::Restarting { .. }
            | Value::Restarted { .. }
            | Value::Overruled
            | Value::BlockTold { .. }
            | Value::Check { .. } => {}
        }
    }

    fn close(&mut self, item: MessageId, close: impl FnOnce(&mut Kind) -> bool) {
        if self
            .messages
            .get_mut(&item)
            .is_some_and(|m| close(&mut m.kind))
        {
            self.history.push(item);
        }
    }

    /// The session's repo. `moved` is where it works now, if the fact says so.
    fn heard_from(
        &mut self,
        id: &SessionId,
        moved: Option<Place>,
        proven: bool,
        at: DateTime<Utc>,
    ) -> Option<RepoName> {
        let known = self.sessions.iter().position(|s| s.id == *id);
        let known = known.map(|known| self.sessions.remove(known));
        let (known, proven_before) = known.map_or((None, None), |s| (Some(s.place), s.proven));
        let place = moved.or(known).unwrap_or_default();
        let repo = place.repo.clone();
        let proven = repo.clone().filter(|_| proven).or(proven_before);
        self.sessions.push(Session {
            id: id.clone(),
            place,
            proven,
            last_seen: at,
        });
        if let Some(repo) = &repo {
            self.repos.retain(|known| known != repo);
            self.repos.push(repo.clone());
        }
        repo
    }

    /// The facts that record that a session is there: none if it is known to be.
    pub fn arrive(&self, speaker: &Speaker, now: DateTime<Utc>) -> Vec<Fact> {
        self.by_session(speaker, [], now)
    }

    /// The facts that record a status, and its id. It is for the operator unless `to`
    /// names a repo. `issue` is one of the speaker's repo, here and below.
    pub fn say(
        &self,
        speaker: &Speaker,
        to: Option<RepoName>,
        text: String,
        issue: Option<IssueNumber>,
        now: DateTime<Utc>,
    ) -> Result<(MessageId, Vec<Fact>), Refusal> {
        let text = not_empty(text)?;
        Ok(self.message(speaker, now, |id| Value::Status {
            id,
            text,
            to,
            issue,
            key: None,
        }))
    }

    /// The facts that record a question, and its id.
    pub fn ask(
        &self,
        speaker: &Speaker,
        ask: Ask,
        files: Vec<Attachment>,
        now: DateTime<Utc>,
    ) -> Result<(MessageId, Vec<Fact>), Refusal> {
        ask.check()?;
        let Ask {
            to,
            text,
            issue,
            parts,
        } = ask;
        let text = not_empty(text)?;
        let (options, parts) = parts.written();
        Ok(self.message(speaker, now, |id| Value::Question {
            id,
            text,
            files,
            to,
            issue,
            options,
            parts,
            key: None,
        }))
    }

    /// The facts that record a document, and its id.
    pub fn show(
        &self,
        speaker: &Speaker,
        text: String,
        files: Vec<Attachment>,
        issue: Option<IssueNumber>,
        now: DateTime<Utc>,
    ) -> Result<(MessageId, Vec<Fact>), Refusal> {
        let files = Files::try_from(files)?;
        Ok(self.message(speaker, now, |id| Value::Document {
            id,
            text,
            files,
            issue,
            key: None,
        }))
    }

    fn message(
        &self,
        speaker: &Speaker,
        now: DateTime<Utc>,
        value: impl FnOnce(MessageId) -> Value,
    ) -> (MessageId, Vec<Fact>) {
        let id = self.next_id();
        (id, self.by_session(speaker, [value(id)], now))
    }

    fn next_id(&self) -> MessageId {
        let last = |id: Option<&MessageId>| id.copied();
        let latest =
            last(self.messages.keys().next_back()).max(last(self.repo_messages.keys().next_back()));
        latest.map_or(MessageId::FIRST, MessageId::next)
    }

    /// What a session did, after where it is, if that is new.
    fn by_session(
        &self,
        speaker: &Speaker,
        values: impl IntoIterator<Item = Value>,
        now: DateTime<Utc>,
    ) -> Vec<Fact> {
        let sender = speaker.who();
        let place = Place {
            dir: sender.dir.clone(),
            repo: Some(sender.repo.clone()),
        };
        let moved = self.session(&sender.id).map(|s| &s.place) != Some(&place);
        let place = moved.then(|| Value::Place {
            dir: sender.dir.clone(),
            repo: sender.repo.clone(),
        });
        let subject = Subject::Session(sender.id.clone());
        place
            .into_iter()
            .chain(values)
            .map(|value| self.fact(subject.clone(), value, now, speaker.source()))
            .collect()
    }

    /// The facts that record the operator's reply, which closes the item. It may also be
    /// a question that one repo asked another. A question in parts takes answers by part,
    /// with [`Bus::answer`], not a reply.
    pub fn reply(
        &self,
        item: MessageId,
        text: String,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, Refusal> {
        let text = not_empty(text)?;
        let session = match self.repo_messages.get(&item) {
            None => match self.open_item(item)?.0 {
                Message {
                    kind: Kind::Question { asked, .. },
                    ..
                } if asked.parts().in_parts() => return Err(Refusal::InParts(item)),
                Message {
                    kind: Kind::Question { .. },
                    ..
                } => return self.answer(item, Filled::one(text)?, now),
                message => &message.session,
            },
            Some(message) => match &message.from {
                Author::Operator => return Err(Refusal::OwnMessage(item)),
                Author::Ludwig => return Err(Refusal::NotAQuestion(item)),
                Author::Session {
                    question: false, ..
                } => return Err(Refusal::NotAQuestion(item)),
                Author::Session { .. } if message.reply.is_some() => {
                    return Err(Refusal::AlreadyClosed(item));
                }
                Author::Session { id, .. } => id,
            },
        };
        Ok(vec![self.by_operator(
            session,
            Value::Reply {
                item,
                text,
                key: None,
            },
            now,
        )])
    }

    /// The facts that record the operator's answers to some parts of a question to him,
    /// each at most [`LONGEST_ANSWER`] characters. It closes once every part is answered.
    pub fn answer(
        &self,
        item: MessageId,
        filled: Filled,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, Refusal> {
        let filled = filled.bounded()?;
        let (message, _) = self.open_item(item)?;
        let asked = message.kind.asked().ok_or(Refusal::NotAQuestion(item))?;
        let value = asked.answer(item, filled)?;
        Ok(vec![self.by_operator(&message.session, value, now)])
    }

    /// Refuses a draft for anything but parts not answered yet of an open question to the
    /// operator. A draft is no fact: it records nothing.
    pub fn may_draft(
        &self,
        item: MessageId,
        parts: impl IntoIterator<Item = PartNo>,
    ) -> Result<(), Refusal> {
        let (message, _) = self.open_item(item)?;
        let asked = message.kind.asked().ok_or(Refusal::NotAQuestion(item))?;
        asked.open_parts(item, parts)
    }

    /// The facts that record that the operator read a document, which closes it.
    pub fn read(&self, document: MessageId, now: DateTime<Utc>) -> Result<Vec<Fact>, Refusal> {
        let (message, _) = self.open_item(document)?;
        match message.kind {
            Kind::Document { .. } => {}
            Kind::Question { .. } | Kind::Status => return Err(Refusal::NotADocument(document)),
        }
        Ok(vec![self.by_operator(
            &message.session,
            Value::Read { document },
            now,
        )])
    }

    /// The facts that put an open item off, or take it back: none if it is so already.
    pub fn later(
        &self,
        item: MessageId,
        later: bool,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, Refusal> {
        let (message, already) = self.open_item(item)?;
        if later == already {
            return Ok(Vec::new());
        }
        Ok(vec![self.by_operator(
            &message.session,
            Value::Later { item, later },
            now,
        )])
    }

    /// An item that is still open, and whether it is put off.
    fn open_item(&self, id: MessageId) -> Result<(&Message, bool), Refusal> {
        match self.item(id)? {
            (message, State::Open { later }) => Ok((message, later)),
            (_, State::Closed { .. }) => Err(Refusal::AlreadyClosed(id)),
        }
    }

    /// An item for the operator.
    fn item(&self, id: MessageId) -> Result<(&Message, State<()>), Refusal> {
        if self.repo_messages.contains_key(&id) {
            return Err(Refusal::ForARepo(id));
        }
        let message = self.messages.get(&id).ok_or(Refusal::UnknownItem(id))?;
        let state = message.kind.state().ok_or(Refusal::UnknownItem(id))?;
        Ok((message, state))
    }

    /// Where a question or a document stands, for the repo that sent it.
    pub fn answer_to(&self, speaker: &Speaker, item: MessageId) -> Result<Answer, Refusal> {
        let for_sender = |from: Option<&RepoName>| match from == Some(speaker.repo()) {
            true => Ok(()),
            false => Err(Refusal::NotFrom {
                item,
                repo: speaker.repo().clone(),
            }),
        };
        if let Some(message) = self.repo_messages.get(&item) {
            let answer = message.answer().ok_or(Refusal::NotAQuestion(item))?;
            for_sender(message.sender())?;
            return Ok(answer);
        }
        let (message, state) = self.item(item)?;
        for_sender(self.repo_of(message))?;
        Ok(match (message.kind.asked(), state) {
            (Some(asked), _) => asked.answer_to(),
            (None, State::Open { later }) => Answer::Open { later },
            (None, State::Closed { .. }) => Answer::Closed {
                reply: message.kind.reply().map(str::to_owned),
                amended: false,
            },
        })
    }

    /// The repo that a message for the operator is from. Without one from its own time it is
    /// the repo that the session was heard from in later.
    fn repo_of<'a>(&'a self, message: &'a Message) -> Option<&'a RepoName> {
        let session = || self.session(&message.session)?.place.repo.as_ref();
        message.repo.as_ref().or_else(session)
    }

    /// All files of a message, for the repo that sent it or the one that it is to.
    pub fn files(&self, speaker: &Speaker, item: MessageId) -> Result<&[Attachment], Refusal> {
        let repo = speaker.repo();
        let (files, is_party) = match self.repo_messages.get(&item) {
            Some(message) => {
                let is_party = message.to == *repo || message.sender() == Some(repo);
                (message.files.as_slice(), is_party)
            }
            None => {
                let (message, _) = self.item(item)?;
                (message.kind.files(), self.repo_of(message) == Some(repo))
            }
        };
        if !is_party {
            let repo = repo.clone();
            return Err(Refusal::NotAParty { item, repo });
        }
        Ok(files)
    }

    /// A message's file, for the operator; they count from 0.
    pub fn file(&self, item: MessageId, n: usize) -> Result<&Attachment, Refusal> {
        let files = match self.repo_messages.get(&item) {
            Some(message) => &message.files,
            None => self.item(item)?.0.kind.files(),
        };
        files.get(n).ok_or(Refusal::UnknownFile(item))
    }

    fn by_operator(&self, session: &SessionId, value: Value, now: DateTime<Utc>) -> Fact {
        let subject = Subject::Session(session.clone());
        self.fact(subject, value, now, Source::Operator)
    }

    /// What the operator does with a device, as a fact: the other way of [`device_fact`].
    pub fn of_device(&self, fact: devices::DeviceFact, now: DateTime<Utc>) -> Fact {
        let (device, value) = match fact {
            devices::DeviceFact::Paired { id, name, hash, .. } => {
                (id, Value::DevicePaired { name, hash })
            }
            devices::DeviceFact::Revoked { id } => (id, Value::DeviceRevoked),
        };
        self.fact(Subject::Device { device }, value, now, Source::Operator)
    }

    /// The log only takes facts in time order, so a clock that was set back must not
    /// produce one older than the latest.
    fn fact(&self, subject: Subject, value: Value, now: DateTime<Utc>, source: Source) -> Fact {
        let at = self.latest.map_or(now, |latest| latest.max(now));
        Fact::new(subject, value, at, source, Operation::Assert)
    }

    fn session(&self, id: &SessionId) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == *id)
    }

    /// When a session was last heard from, if it ever was.
    pub fn last_seen(&self, session: &SessionId) -> Option<DateTime<Utc>> {
        self.session(session).map(|session| session.last_seen)
    }

    /// The sessions of a repo, by what is proven or else by their own word.
    pub fn sessions_of<'a>(&'a self, repo: &'a RepoName) -> impl Iterator<Item = &'a SessionId> {
        let of_repo = move |s: &&Session| s.known_repo() == Some(repo);
        self.sessions
            .iter()
            .filter(of_repo)
            .map(|session| &session.id)
    }

    /// When a session of the repo was last heard from, if one ever was.
    pub fn last_heard(&self, repo: &RepoName) -> Option<DateTime<Utc>> {
        self.sessions_of(repo)
            .filter_map(|id| self.last_seen(id))
            .max()
    }

    /// The repo whose own door the session came through, if it ever did.
    pub fn proven_repo(&self, session: &SessionId) -> Option<&RepoName> {
        self.session(session)?.proven.as_ref()
    }

    /// Whether it is a question, to the operator or to a repo, without an answer.
    pub fn is_open_question(&self, id: MessageId) -> bool {
        match self.repo_messages.get(&id) {
            Some(message) => message.is_open(),
            None => self.messages.get(&id).is_some_and(|message| {
                let open = matches!(message.kind.state(), Some(State::Open { .. }));
                open && matches!(message.kind, Kind::Question { .. })
            }),
        }
    }

    /// What the page shows, with times in `zone`.
    /// `colors` are those of the listed repos.
    pub fn view<Z: TimeZone>(&self, zone: &Z, colors: &view::Colors) -> View
    where
        Z::Offset: std::fmt::Display,
    {
        view::derive(self, zone, colors)
    }
}

/// Where a fact says that its session works.
fn place_of(value: &Value) -> Option<Place> {
    match value {
        Value::Directory(dir) => Some(Place {
            dir: dir.clone(),
            repo: None,
        }),
        Value::Place { dir, repo } => Some(Place {
            dir: dir.clone(),
            repo: Some(repo.clone()),
        }),
        _ => None,
    }
}

/// `None` without a repo, which no session that wrote to one has been.
fn author(id: SessionId, repo: Option<RepoName>, proven: bool, question: bool) -> Option<Author> {
    let from = Origin {
        repo: repo?,
        proven,
    };
    Some(Author::Session { id, from, question })
}

fn not_empty(text: String) -> Result<String, Refusal> {
    if text.trim().is_empty() {
        return Err(Refusal::EmptyText);
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use attachment::{ContentHash, FileKind};

    fn at(minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 21, 11, minute, 0).unwrap()
    }

    fn sender(id: &str) -> Speaker {
        sender_in(id, &format!("/projects/{id}"))
    }

    fn sender_in(id: &str, dir: &str) -> Speaker {
        let claim = Sender {
            id: id.parse().unwrap(),
            dir: dir.into(),
            repo: id.parse().unwrap(),
        };
        Door::Shared.admit(claim, &Bus::default()).unwrap()
    }

    fn attachment(name: &str) -> Attachment {
        Attachment {
            name: name.into(),
            kind: FileKind::Text,
            hash: ContentHash::of(name.as_bytes()),
        }
    }

    impl Bus {
        pub(crate) fn sent(&mut self, sent: Result<(MessageId, Vec<Fact>), Refusal>) -> MessageId {
            let (id, facts) = sent.unwrap();
            self.apply(facts);
            id
        }

        fn asked(&mut self, session: &str, text: &str, minute: u32) -> MessageId {
            self.sent(self.ask(&sender(session), Ask::new(None, text), vec![], at(minute)))
        }

        fn said(&mut self, session: &str, text: &str, minute: u32) -> MessageId {
            self.sent(self.say(&sender(session), None, text.into(), None, at(minute)))
        }

        fn shown(&mut self, session: &str, name: &str, minute: u32) -> MessageId {
            let files = vec![attachment(name)];
            self.sent(self.show(&sender(session), String::new(), files, None, at(minute)))
        }
    }

    #[test]
    fn a_question_is_open_until_it_is_answered() {
        let mut bus = Bus::default();
        let id = bus.asked("a", "Which port?", 0);
        assert_eq!(
            bus.answer_to(&sender("a"), id),
            Ok(Answer::Open { later: false })
        );

        let facts = bus.reply(id, "5839".into(), at(1)).unwrap();
        assert_eq!(
            bus.answer_to(&sender("a"), id),
            Ok(Answer::Open { later: false }),
            "deciding changes nothing"
        );
        bus.apply(facts);
        assert_eq!(
            bus.answer_to(&sender("a"), id),
            Ok(Answer::Closed {
                reply: Some("5839".into()),
                amended: false,
            })
        );
    }

    #[test]
    fn a_document_is_closed_by_reading_it_or_by_a_reply() {
        let mut bus = Bus::default();
        let (one, two) = (bus.shown("a", "one", 0), bus.shown("a", "two", 0));
        bus.apply(bus.read(one, at(1)).unwrap());
        bus.apply(bus.reply(two, "Nice".into(), at(1)).unwrap());
        assert_eq!(
            bus.answer_to(&sender("a"), one),
            Ok(Answer::Closed {
                reply: None,
                amended: false
            })
        );
        assert_eq!(
            bus.answer_to(&sender("a"), two),
            Ok(Answer::Closed {
                reply: Some("Nice".into()),
                amended: false,
            })
        );
    }

    #[test]
    fn an_item_can_be_put_off_and_taken_back() {
        let mut bus = Bus::default();
        for id in [bus.asked("a", "Which port?", 0), bus.shown("a", "one", 0)] {
            assert_eq!(bus.later(id, false, at(1)), Ok(vec![]), "nothing to record");
            bus.apply(bus.later(id, true, at(1)).unwrap());
            assert_eq!(
                bus.answer_to(&sender("a"), id),
                Ok(Answer::Open { later: true })
            );
            assert_eq!(bus.later(id, true, at(1)), Ok(vec![]), "nothing to record");
            bus.apply(bus.later(id, false, at(2)).unwrap());
            assert_eq!(
                bus.answer_to(&sender("a"), id),
                Ok(Answer::Open { later: false })
            );

            bus.apply(bus.later(id, true, at(3)).unwrap());
            bus.apply(bus.reply(id, "Now".into(), at(4)).unwrap());
            assert_eq!(
                bus.answer_to(&sender("a"), id),
                Ok(Answer::Closed {
                    reply: Some("Now".into()),
                    amended: false,
                })
            );
        }
    }

    #[test]
    fn each_refusal_has_its_own_error() {
        let mut bus = Bus::default();
        let question = bus.asked("a", "Which port?", 0);
        let document = bus.shown("a", "one", 0);
        let status = bus.said("a", "Building", 0);
        let unknown = status.next();
        let a = sender("a");

        assert_eq!(
            bus.say(&a, None, "".into(), None, at(1)),
            Err(Refusal::EmptyText)
        );
        assert_eq!(
            bus.ask(&a, Ask::new(None, "\t"), vec![], at(1)),
            Err(Refusal::EmptyText)
        );
        let utsikt: RepoName = "utsikt".parse().unwrap();
        let offering = Ask {
            parts: Parts::One(Options::new(vec!["Yes".into()]).unwrap()),
            ..Ask::new(Some(utsikt.clone()), "Port?")
        };
        assert_eq!(
            bus.ask(&a, offering, vec![], at(1)),
            Err(Refusal::BadOptions(BadOptions::ToARepo(utsikt)))
        );
        assert_eq!(
            bus.show(&a, "Look".into(), vec![], None, at(1)),
            Err(Refusal::NoFiles(NoFiles))
        );
        assert_eq!(
            bus.reply(question, " \n".into(), at(1)),
            Err(Refusal::EmptyText)
        );
        assert_eq!(
            bus.read(question, at(1)),
            Err(Refusal::NotADocument(question))
        );
        for id in [status, unknown] {
            let refused = Err(Refusal::UnknownItem(id));
            assert_eq!(bus.reply(id, "x".into(), at(1)), refused);
            assert_eq!(bus.read(id, at(1)), refused);
            assert_eq!(bus.later(id, true, at(1)), refused);
            assert_eq!(
                bus.answer_to(&sender("a"), id),
                Err(Refusal::UnknownItem(id))
            );
            assert_eq!(bus.file(id, 0), Err(Refusal::UnknownItem(id)));
        }

        bus.apply(bus.reply(question, "5839".into(), at(1)).unwrap());
        bus.apply(bus.read(document, at(1)).unwrap());
        for id in [question, document] {
            let refused = Err(Refusal::AlreadyClosed(id));
            assert_eq!(bus.reply(id, "80".into(), at(1)), refused);
            assert_eq!(bus.read(id, at(1)), refused);
            assert_eq!(bus.later(id, true, at(1)), refused);
        }
    }

    #[test]
    fn a_question_in_parts_is_answered_part_by_part() {
        let mut bus = Bus::default();
        let parts = ["Who?", "Port?"].map(|t| (t.to_owned(), vec![])).into();
        let ask = Ask {
            parts: Parts::new(vec![], parts).unwrap(),
            ..Ask::new(None, "Vision")
        };
        let id = bus.sent(bus.ask(&sender("a"), ask, vec![], at(0)));
        let part = |n: &str| n.parse::<PartNo>().unwrap();
        let filled = |answers: &[(&str, &str)]| {
            let answers = answers.iter().map(|&(n, t)| (part(n), t.to_owned()));
            Filled::new(answers.collect()).unwrap()
        };
        let a = sender("a");
        bus.apply(bus.answer(id, filled(&[("2", "8080")]), at(1)).unwrap());
        let open = OpenPart {
            part: part("1"),
            text: "Who?".into(),
        };
        let port = GivenPart {
            part: part("2"),
            text: "Port?".into(),
            answer: "8080".into(),
            submit: 1,
            amended: false,
        };
        assert_eq!(
            bus.answer_to(&a, id),
            Ok(Answer::Parts {
                given: vec![port.clone()],
                open: vec![open],
                later: false
            })
        );
        assert!(bus.is_open_question(id));
        assert!(bus.history.is_empty());

        let refused = bus.answer(id, filled(&[("1", "Me"), ("2", "80")]), at(2));
        let answered = Refusal::PartAnswered {
            item: id,
            part: part("2"),
        };
        assert_eq!(refused, Err(answered));
        let refused = bus.answer(id, filled(&[("3", "x")]), at(2));
        assert_eq!(
            refused,
            Err(Refusal::UnknownPart {
                item: id,
                part: part("3")
            })
        );

        let refused = bus.reply(id, "Me".into(), at(3));
        assert_eq!(refused, Err(Refusal::InParts(id)));
        assert_eq!(
            refused.unwrap_err().to_string(),
            format!("{id} is a question in parts: answer each part in its own box")
        );
        bus.apply(bus.answer(id, filled(&[("1", "Me")]), at(3)).unwrap());
        let who = GivenPart {
            part: part("1"),
            text: "Who?".into(),
            answer: "Me".into(),
            submit: 2,
            amended: false,
        };
        assert_eq!(
            bus.answer_to(&a, id),
            Ok(Answer::Parts {
                given: vec![who, port],
                open: vec![],
                later: false
            })
        );
        assert!(!bus.is_open_question(id));
        assert_eq!(bus.history, [id]);
        let closed = bus.answer(id, filled(&[("1", "x")]), at(4));
        assert_eq!(closed, Err(Refusal::AlreadyClosed(id)));
    }

    #[test]
    fn only_a_question_to_the_operator_takes_answers_to_parts() {
        let mut bus = Bus::default();
        let document = bus.shown("a", "one", 0);
        let one = Filled::one("Yes".into()).unwrap();
        let refused = bus.answer(document, one.clone(), at(1));
        assert_eq!(refused, Err(Refusal::NotAQuestion(document)));
        let to_b = Ask::new(Some("b".parse().unwrap()), "Port?");
        let to_b = bus.sent(bus.ask(&sender("a"), to_b, vec![], at(1)));
        assert_eq!(bus.answer(to_b, one, at(1)), Err(Refusal::ForARepo(to_b)));
    }

    #[test]
    fn files_are_found_by_their_place() {
        let mut bus = Bus::default();
        let files = vec![attachment("one"), attachment("two")];
        let id = bus.sent(bus.ask(&sender("a"), Ask::new(None, "Which?"), files, at(0)));
        assert_eq!(bus.file(id, 1), Ok(&attachment("two")));
        assert_eq!(bus.file(id, 2), Err(Refusal::UnknownFile(id)));
    }

    #[test]
    fn ids_count_up_from_one_across_sessions() {
        let mut bus = Bus::default();
        let ids = [
            bus.asked("a", "1", 0),
            bus.said("b", "2", 0),
            bus.asked("a", "3", 0),
        ];
        assert_eq!(ids.map(|id| id.to_string()), ["1", "2", "3"]);
    }

    #[test]
    fn a_directory_is_recorded_only_when_it_changes() {
        let mut bus = Bus::default();
        bus.said("a", "one", 0);
        let (_, facts) = bus
            .say(&sender("a"), None, "two".into(), None, at(1))
            .unwrap();
        assert_eq!(facts.len(), 1);

        let elsewhere = sender_in("a", "/elsewhere");
        let (_, facts) = bus
            .say(&elsewhere, None, "three".into(), None, at(1))
            .unwrap();
        assert_eq!(
            facts[0].value(),
            &Value::Place {
                dir: "/elsewhere".into(),
                repo: "a".parse().unwrap()
            }
        );
    }

    #[test]
    fn a_clock_set_back_does_not_produce_older_facts() {
        let mut bus = Bus::default();
        bus.said("a", "one", 5);
        let (_, facts) = bus
            .say(&sender("a"), None, "two".into(), None, at(1))
            .unwrap();
        assert_eq!(facts[0].timestamp(), &at(5));
    }
}
