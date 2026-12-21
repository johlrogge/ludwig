//! What Ludwig remembers: sessions, their messages and the operator's replies.
//!
//! The facts are in [`fact`], [`Bus`] is their one fold, and [`view`] derives what
//! the page shows. Nothing here reads a clock or does I/O.

mod fact;
pub mod view;

use std::collections::BTreeMap;

use attachment::Attachment;
use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use stainless_facts::Operation;

pub use fact::{EmptySessionId, Fact, Files, MessageId, NoFiles, Sender, SessionId, Source, Value};
use view::View;

/// Why a message, or what the operator did with one, was not accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("the text is empty")]
    EmptyText,
    #[error(transparent)]
    NoFiles(#[from] NoFiles),
    #[error("there is no question or document {0}")]
    UnknownItem(MessageId),
    #[error("{0} is already closed")]
    AlreadyClosed(MessageId),
    #[error("{0} is a question: only a reply closes it")]
    NotADocument(MessageId),
    #[error("{0} has no such file")]
    UnknownFile(MessageId),
}

/// Where an item stands, for the session that sent it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// `later` if the operator put it off.
    Open { later: bool },
    /// Without a reply if it is a document that was only marked as read.
    Closed { reply: Option<String> },
}

/// The fold of every fact. Methods that return facts only decide what to record; the
/// state changes when those facts are [applied](Self::apply), after they are stored.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Bus {
    /// Least recently heard from first.
    sessions: Vec<Session>,
    messages: BTreeMap<MessageId, Message>,
    /// Statuses and closed items, in the order they became so.
    history: Vec<MessageId>,
    latest: Option<DateTime<Utc>>,
}

#[derive(Debug, PartialEq, Eq)]
struct Session {
    id: SessionId,
    dir: String,
    last_seen: DateTime<Utc>,
}

#[derive(Debug, PartialEq, Eq)]
struct Message {
    session: SessionId,
    at: DateTime<Utc>,
    text: String,
    kind: Kind,
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Status,
    Question {
        files: Vec<Attachment>,
        state: State<String>,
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

    fn as_ref(&self) -> State<&R> {
        match self {
            Self::Open { later } => State::Open { later: *later },
            Self::Closed { at, reply } => State::Closed { at: *at, reply },
        }
    }

    fn map<S>(self, reply_as: impl FnOnce(R) -> S) -> State<S> {
        match self {
            Self::Open { later } => State::Open { later },
            Self::Closed { at, reply } => State::Closed {
                at,
                reply: reply_as(reply),
            },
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
    fn state(&self) -> Option<State<Option<&str>>> {
        match self {
            Self::Status => None,
            Self::Question { state, .. } => Some(state.as_ref().map(|r| Some(r.as_str()))),
            Self::Document { state, .. } => Some(state.as_ref().map(Option::as_deref)),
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
            let (session, value, at, _, operation) = fact.into_parts();
            self.latest = self.latest.max(Some(at));
            if operation == Operation::Assert {
                self.assert(session, value, at);
            }
        }
    }

    fn assert(&mut self, session: SessionId, value: Value, at: DateTime<Utc>) {
        match value {
            Value::Directory(dir) => self.heard_from(session, at).dir = dir,
            Value::Status { id, text } => {
                self.post(id, session, at, text, Kind::Status);
                self.history.push(id);
            }
            Value::Question { id, text, files } => {
                let state = State::NEW;
                self.post(id, session, at, text, Kind::Question { files, state });
            }
            Value::Document { id, text, files } => {
                let state = State::NEW;
                self.post(id, session, at, text, Kind::Document { files, state });
            }
            Value::Reply { item, text } => self.close(item, |kind| match kind {
                Kind::Status => false,
                Kind::Question { state, .. } => state.close(at, text),
                Kind::Document { state, .. } => state.close(at, Some(text)),
            }),
            Value::Read { document } => self.close(document, |kind| match kind {
                Kind::Status | Kind::Question { .. } => false,
                Kind::Document { state, .. } => state.close(at, None),
            }),
            Value::Later { item, later } => {
                match self.messages.get_mut(&item).map(|m| &mut m.kind) {
                    Some(Kind::Question { state, .. }) => state.put_off(later),
                    Some(Kind::Document { state, .. }) => state.put_off(later),
                    Some(Kind::Status) | None => {}
                }
            }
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

    fn post(
        &mut self,
        id: MessageId,
        session: SessionId,
        at: DateTime<Utc>,
        text: String,
        kind: Kind,
    ) {
        self.heard_from(session.clone(), at);
        self.messages.insert(
            id,
            Message {
                session,
                at,
                text,
                kind,
            },
        );
    }

    fn heard_from(&mut self, id: SessionId, at: DateTime<Utc>) -> &mut Session {
        let known = self.sessions.iter().position(|s| s.id == id);
        let dir = known.map_or_else(String::new, |known| self.sessions.remove(known).dir);
        self.sessions.push_mut(Session {
            id,
            dir,
            last_seen: at,
        })
    }

    /// The facts that record a status, and its id.
    pub fn say(
        &self,
        sender: &Sender,
        text: String,
        now: DateTime<Utc>,
    ) -> Result<(MessageId, Vec<Fact>), Refusal> {
        let text = not_empty(text)?;
        Ok(self.message(sender, now, |id| Value::Status { id, text }))
    }

    /// The facts that record a question, and its id.
    pub fn ask(
        &self,
        sender: &Sender,
        text: String,
        files: Vec<Attachment>,
        now: DateTime<Utc>,
    ) -> Result<(MessageId, Vec<Fact>), Refusal> {
        let text = not_empty(text)?;
        Ok(self.message(sender, now, |id| Value::Question { id, text, files }))
    }

    /// The facts that record a document, and its id.
    pub fn show(
        &self,
        sender: &Sender,
        text: String,
        files: Vec<Attachment>,
        now: DateTime<Utc>,
    ) -> Result<(MessageId, Vec<Fact>), Refusal> {
        let files = Files::try_from(files)?;
        Ok(self.message(sender, now, |id| Value::Document { id, text, files }))
    }

    fn message(
        &self,
        sender: &Sender,
        now: DateTime<Utc>,
        value: impl FnOnce(MessageId) -> Value,
    ) -> (MessageId, Vec<Fact>) {
        let id = self
            .messages
            .last_key_value()
            .map_or(MessageId::FIRST, |(last, _)| last.next());
        let moved = self.session(&sender.id).map(|s| &s.dir) != Some(&sender.dir);
        let directory = moved.then(|| Value::Directory(sender.dir.clone()));
        let facts = directory
            .into_iter()
            .chain([value(id)])
            .map(|value| self.fact(sender.id.clone(), value, now, Source::Session))
            .collect();
        (id, facts)
    }

    /// The facts that record the operator's reply, which closes the item.
    pub fn reply(
        &self,
        item: MessageId,
        text: String,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, Refusal> {
        let text = not_empty(text)?;
        let (message, _) = self.open_item(item)?;
        Ok(vec![self.by_operator(
            message,
            Value::Reply { item, text },
            now,
        )])
    }

    /// The facts that record that the operator read a document, which closes it.
    pub fn read(&self, document: MessageId, now: DateTime<Utc>) -> Result<Vec<Fact>, Refusal> {
        let (message, _) = self.open_item(document)?;
        match message.kind {
            Kind::Document { .. } => {}
            Kind::Question { .. } | Kind::Status => return Err(Refusal::NotADocument(document)),
        }
        Ok(vec![self.by_operator(
            message,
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
            message,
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

    fn item(&self, id: MessageId) -> Result<(&Message, State<Option<&str>>), Refusal> {
        let message = self.messages.get(&id).ok_or(Refusal::UnknownItem(id))?;
        let state = message.kind.state().ok_or(Refusal::UnknownItem(id))?;
        Ok((message, state))
    }

    pub fn answer_to(&self, item: MessageId) -> Result<Answer, Refusal> {
        Ok(match self.item(item)?.1 {
            State::Open { later } => Answer::Open { later },
            State::Closed { reply, .. } => Answer::Closed {
                reply: reply.map(str::to_owned),
            },
        })
    }

    /// An item's file; they count from 0.
    pub fn file(&self, item: MessageId, n: usize) -> Result<&Attachment, Refusal> {
        let (message, _) = self.item(item)?;
        let file = message.kind.files().get(n);
        file.ok_or(Refusal::UnknownFile(item))
    }

    fn by_operator(&self, message: &Message, value: Value, now: DateTime<Utc>) -> Fact {
        self.fact(message.session.clone(), value, now, Source::Operator)
    }

    /// The log only takes facts in time order, so a clock that was set back must not
    /// produce one older than the latest.
    fn fact(&self, session: SessionId, value: Value, now: DateTime<Utc>, source: Source) -> Fact {
        let at = self.latest.map_or(now, |latest| latest.max(now));
        Fact::new(session, value, at, source, Operation::Assert)
    }

    fn session(&self, id: &SessionId) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == *id)
    }

    /// What the page shows, with times in `zone`.
    pub fn view<Z: TimeZone>(&self, zone: &Z) -> View
    where
        Z::Offset: std::fmt::Display,
    {
        view::derive(self, zone)
    }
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

    fn sender(id: &str) -> Sender {
        Sender {
            id: id.parse().unwrap(),
            dir: format!("/projects/{id}"),
        }
    }

    fn attachment(name: &str) -> Attachment {
        Attachment {
            name: name.into(),
            kind: FileKind::Text,
            hash: ContentHash::of(name.as_bytes()),
        }
    }

    impl Bus {
        fn sent(&mut self, sent: Result<(MessageId, Vec<Fact>), Refusal>) -> MessageId {
            let (id, facts) = sent.unwrap();
            self.apply(facts);
            id
        }

        fn asked(&mut self, session: &str, text: &str, minute: u32) -> MessageId {
            self.sent(self.ask(&sender(session), text.into(), Vec::new(), at(minute)))
        }

        fn said(&mut self, session: &str, text: &str, minute: u32) -> MessageId {
            self.sent(self.say(&sender(session), text.into(), at(minute)))
        }

        fn shown(&mut self, session: &str, name: &str, minute: u32) -> MessageId {
            let files = vec![attachment(name)];
            self.sent(self.show(&sender(session), String::new(), files, at(minute)))
        }
    }

    #[test]
    fn a_question_is_open_until_it_is_answered() {
        let mut bus = Bus::default();
        let id = bus.asked("a", "Which port?", 0);
        assert_eq!(bus.answer_to(id), Ok(Answer::Open { later: false }));

        let facts = bus.reply(id, "5839".into(), at(1)).unwrap();
        assert_eq!(
            bus.answer_to(id),
            Ok(Answer::Open { later: false }),
            "deciding changes nothing"
        );
        bus.apply(facts);
        assert_eq!(
            bus.answer_to(id),
            Ok(Answer::Closed {
                reply: Some("5839".into())
            })
        );
    }

    #[test]
    fn a_document_is_closed_by_reading_it_or_by_a_reply() {
        let mut bus = Bus::default();
        let (one, two) = (bus.shown("a", "one", 0), bus.shown("a", "two", 0));
        bus.apply(bus.read(one, at(1)).unwrap());
        bus.apply(bus.reply(two, "Nice".into(), at(1)).unwrap());
        assert_eq!(bus.answer_to(one), Ok(Answer::Closed { reply: None }));
        assert_eq!(
            bus.answer_to(two),
            Ok(Answer::Closed {
                reply: Some("Nice".into())
            })
        );
    }

    #[test]
    fn an_item_can_be_put_off_and_taken_back() {
        let mut bus = Bus::default();
        for id in [bus.asked("a", "Which port?", 0), bus.shown("a", "one", 0)] {
            assert_eq!(bus.later(id, false, at(1)), Ok(vec![]), "nothing to record");
            bus.apply(bus.later(id, true, at(1)).unwrap());
            assert_eq!(bus.answer_to(id), Ok(Answer::Open { later: true }));
            assert_eq!(bus.later(id, true, at(1)), Ok(vec![]), "nothing to record");
            bus.apply(bus.later(id, false, at(2)).unwrap());
            assert_eq!(bus.answer_to(id), Ok(Answer::Open { later: false }));

            bus.apply(bus.later(id, true, at(3)).unwrap());
            bus.apply(bus.reply(id, "Now".into(), at(4)).unwrap());
            assert_eq!(
                bus.answer_to(id),
                Ok(Answer::Closed {
                    reply: Some("Now".into())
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

        assert_eq!(bus.say(&a, "".into(), at(1)), Err(Refusal::EmptyText));
        assert_eq!(
            bus.ask(&a, "\t".into(), vec![], at(1)),
            Err(Refusal::EmptyText)
        );
        assert_eq!(
            bus.show(&a, "Look".into(), vec![], at(1)),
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
            assert_eq!(bus.answer_to(id), Err(Refusal::UnknownItem(id)));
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
    fn files_are_found_by_their_place() {
        let mut bus = Bus::default();
        let files = vec![attachment("one"), attachment("two")];
        let id = bus.sent(bus.ask(&sender("a"), "Which?".into(), files, at(0)));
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
        let (_, facts) = bus.say(&sender("a"), "two".into(), at(1)).unwrap();
        assert_eq!(facts.len(), 1);

        let elsewhere = Sender {
            dir: "/elsewhere".into(),
            ..sender("a")
        };
        let (_, facts) = bus.say(&elsewhere, "three".into(), at(1)).unwrap();
        assert_eq!(facts[0].value(), &Value::Directory("/elsewhere".into()));
    }

    #[test]
    fn a_clock_set_back_does_not_produce_older_facts() {
        let mut bus = Bus::default();
        bus.said("a", "one", 5);
        let (_, facts) = bus.say(&sender("a"), "two".into(), at(1)).unwrap();
        assert_eq!(facts[0].timestamp(), &at(5));
    }
}
