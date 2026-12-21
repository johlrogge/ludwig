//! What Ludwig remembers: sessions, their messages and Joakim's answers.
//!
//! The facts are in [`fact`], [`Bus`] is their one fold, and [`view`] derives what
//! the page shows. Nothing here reads a clock or does I/O.

mod fact;
pub mod view;

use std::collections::BTreeMap;

use chrono::{DateTime, TimeZone, Utc};
use stainless_facts::Operation;

pub use fact::{EmptySessionId, Fact, MessageId, Sender, SessionId, Source, Value};
use view::View;

/// Why a message or an answer was not accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("the text is empty")]
    EmptyText,
    #[error("there is no question {0}")]
    UnknownQuestion(MessageId),
    #[error("question {0} is already answered")]
    AlreadyAnswered(MessageId),
}

/// The fold of every fact. [`say`](Self::say), [`ask`](Self::ask) and
/// [`answer`](Self::answer) only decide which facts to record; the state changes when
/// those facts are [applied](Self::apply), after they are stored.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Bus {
    /// Least recently heard from first.
    sessions: Vec<Session>,
    messages: BTreeMap<MessageId, Message>,
    /// Statuses and answered questions, in the order they became so.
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
    Question(Option<Answer>),
}

#[derive(Debug, PartialEq, Eq)]
struct Answer {
    at: DateTime<Utc>,
    text: String,
}

impl Bus {
    pub fn replay(facts: impl IntoIterator<Item = Fact>) -> Self {
        let mut bus = Self::default();
        bus.apply(facts);
        bus
    }

    /// Fold facts in. The methods below never produce a fact that doesn't fit the
    /// state, such as an answer without its question; one is skipped here.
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
            Value::Question { id, text } => {
                self.post(id, session, at, text, Kind::Question(None));
            }
            Value::Answer { question, text } => {
                if let Some(Message {
                    kind: Kind::Question(answer @ None),
                    ..
                }) = self.messages.get_mut(&question)
                {
                    *answer = Some(Answer { at, text });
                    self.history.push(question);
                }
            }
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
        self.message(sender, text, now, |id, text| Value::Status { id, text })
    }

    /// The facts that record a question, and its id.
    pub fn ask(
        &self,
        sender: &Sender,
        text: String,
        now: DateTime<Utc>,
    ) -> Result<(MessageId, Vec<Fact>), Refusal> {
        self.message(sender, text, now, |id, text| Value::Question { id, text })
    }

    fn message(
        &self,
        sender: &Sender,
        text: String,
        now: DateTime<Utc>,
        value: impl FnOnce(MessageId, String) -> Value,
    ) -> Result<(MessageId, Vec<Fact>), Refusal> {
        let text = not_empty(text)?;
        let id = self
            .messages
            .last_key_value()
            .map_or(MessageId::FIRST, |(last, _)| last.next());
        let moved = self.session(&sender.id).map(|s| &s.dir) != Some(&sender.dir);
        let directory = moved.then(|| Value::Directory(sender.dir.clone()));
        let facts = directory
            .into_iter()
            .chain([value(id, text)])
            .map(|value| self.fact(sender.id.clone(), value, now, Source::Session))
            .collect();
        Ok((id, facts))
    }

    /// The facts that record Joakim's answer to a question.
    pub fn answer(
        &self,
        question: MessageId,
        text: String,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, Refusal> {
        let text = not_empty(text)?;
        if self.answer_to(question)?.is_some() {
            return Err(Refusal::AlreadyAnswered(question));
        }
        let session = self.messages[&question].session.clone();
        let value = Value::Answer { question, text };
        Ok(vec![self.fact(session, value, now, Source::Joakim)])
    }

    /// The answer to a question, or `None` while it is open.
    pub fn answer_to(&self, question: MessageId) -> Result<Option<&str>, Refusal> {
        match self.messages.get(&question).map(|m| &m.kind) {
            Some(Kind::Question(answer)) => Ok(answer.as_ref().map(|a| a.text.as_str())),
            Some(Kind::Status) | None => Err(Refusal::UnknownQuestion(question)),
        }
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

    fn at(minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 21, 11, minute, 0).unwrap()
    }

    fn sender(id: &str) -> Sender {
        Sender {
            id: id.parse().unwrap(),
            dir: format!("/projects/{id}"),
        }
    }

    impl Bus {
        fn asked(&mut self, session: &str, text: &str, minute: u32) -> MessageId {
            let (id, facts) = self.ask(&sender(session), text.into(), at(minute)).unwrap();
            self.apply(facts);
            id
        }

        fn said(&mut self, session: &str, text: &str, minute: u32) -> MessageId {
            let (id, facts) = self.say(&sender(session), text.into(), at(minute)).unwrap();
            self.apply(facts);
            id
        }
    }

    #[test]
    fn a_question_is_open_until_it_is_answered() {
        let mut bus = Bus::default();
        let id = bus.asked("a", "Which port?", 0);
        assert_eq!(bus.answer_to(id), Ok(None));

        let facts = bus.answer(id, "5839".into(), at(1)).unwrap();
        assert_eq!(bus.answer_to(id), Ok(None), "deciding changes nothing");
        bus.apply(facts);
        assert_eq!(bus.answer_to(id), Ok(Some("5839")));
    }

    #[test]
    fn each_refusal_has_its_own_error() {
        let mut bus = Bus::default();
        let question = bus.asked("a", "Which port?", 0);
        let status = bus.said("a", "Building", 0);
        let unknown = status.next();

        let answer = |bus: &Bus, id, text: &str| bus.answer(id, text.into(), at(1)).unwrap_err();
        assert_eq!(answer(&bus, question, " \n"), Refusal::EmptyText);
        assert_eq!(
            answer(&bus, unknown, "x"),
            Refusal::UnknownQuestion(unknown)
        );
        assert_eq!(answer(&bus, status, "x"), Refusal::UnknownQuestion(status));
        assert_eq!(
            bus.answer_to(unknown),
            Err(Refusal::UnknownQuestion(unknown))
        );

        bus.apply(bus.answer(question, "5839".into(), at(1)).unwrap());
        assert_eq!(
            answer(&bus, question, "80"),
            Refusal::AlreadyAnswered(question)
        );
        assert_eq!(
            bus.say(&sender("a"), "".into(), at(1)),
            Err(Refusal::EmptyText)
        );
        assert_eq!(
            bus.ask(&sender("a"), "\t".into(), at(1)),
            Err(Refusal::EmptyText)
        );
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
