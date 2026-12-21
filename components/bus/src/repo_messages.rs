//! Messages to a repo, from the operator or from a session of any repo: who may take
//! one, and who may answer it.

use std::collections::BTreeMap;

use attachment::Attachment;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::view::{FileLink, links};
use crate::{
    Answer, Bus, Fact, MessageId, Refusal, RepoName, Sender, SessionId, Source, Subject, Value,
    not_empty,
};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RepoMessage {
    pub from: Author,
    pub to: RepoName,
    pub at: DateTime<Utc>,
    pub text: String,
    pub files: Vec<Attachment>,
    pub taken: bool,
    pub reply: Option<RepoReply>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Author {
    Operator,
    Session {
        id: SessionId,
        /// Where the session worked when it sent the message.
        repo: RepoName,
        question: bool,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RepoReply {
    /// `None` for the operator.
    pub from: Option<RepoName>,
    pub at: DateTime<Utc>,
    pub text: String,
}

impl RepoMessage {
    pub fn new(from: Author, to: RepoName, at: DateTime<Utc>, text: String) -> Self {
        Self {
            from,
            to,
            at,
            text,
            files: Vec::new(),
            taken: false,
            reply: None,
        }
    }

    /// The sending repo, or `None` for the operator.
    pub fn sender(&self) -> Option<&RepoName> {
        match &self.from {
            Author::Operator => None,
            Author::Session { repo, .. } => Some(repo),
        }
    }

    fn is_question(&self) -> bool {
        matches!(self.from, Author::Session { question: true, .. })
    }

    /// Whether it is a question without an answer.
    pub fn is_open(&self) -> bool {
        self.is_question() && self.reply.is_none()
    }

    /// Where a question stands; nothing else has an answer.
    pub fn answer(&self) -> Option<Answer> {
        self.is_question().then(|| match &self.reply {
            None => Answer::Open { later: false },
            Some(reply) => match reply.from.clone() {
                None => Answer::Closed {
                    reply: Some(reply.text.clone()),
                },
                Some(by) => Answer::Answered {
                    by,
                    reply: reply.text.clone(),
                },
            },
        })
    }

    /// Whether the receiving repo still owes a reply.
    fn awaits_repo(&self) -> bool {
        self.reply.is_none() && (self.is_question() || self.from == Author::Operator)
    }

    fn incoming(&self, id: MessageId) -> Incoming {
        let wants = match (&self.from, &self.reply) {
            (Author::Operator, None) => Wants::Reply,
            (Author::Session { question: true, .. }, None) => Wants::Answer,
            (Author::Session { question: true, .. }, Some(reply)) => {
                Wants::Answered(reply.text.clone())
            }
            (Author::Operator, Some(_)) | (Author::Session { .. }, _) => Wants::Nothing,
        };
        Incoming {
            id,
            from: self.sender().cloned(),
            text: self.text.clone(),
            files: links(id, &self.files),
            wants,
        }
    }
}

/// A message as the receiving repo gets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incoming {
    pub id: MessageId,
    /// `None` for the operator.
    pub from: Option<RepoName>,
    pub text: String,
    pub files: Vec<FileLink>,
    pub wants: Wants,
}

/// What a message wants from the repo that gets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wants {
    /// It is a question.
    Answer,
    /// It is a question that the operator answered before the repo got it.
    Answered(String),
    /// It is from the operator, who wants to hear when it is acted on.
    Reply,
    /// It is a status, or it has its reply.
    Nothing,
}

impl Bus {
    /// The facts that record a message from the operator to a repo, and its id.
    pub fn write_to(
        &self,
        repo: RepoName,
        text: String,
        now: DateTime<Utc>,
    ) -> Result<(MessageId, Vec<Fact>), Refusal> {
        let text = not_empty(text)?;
        let id = self.next_id();
        let value = Value::Message { id, text };
        let fact = self.fact(Subject::Repo { repo }, value, now, Source::Operator);
        Ok((id, vec![fact]))
    }

    /// The facts that record that a session has got a message to its repo.
    pub fn take(
        &self,
        sender: &Sender,
        message: MessageId,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, Refusal> {
        if self.message_for(&sender.repo, message)?.taken {
            return Err(Refusal::AlreadyTaken(message));
        }
        Ok(self.by_session(sender, [Value::Taken { message }], now))
    }

    /// The facts that record a session's reply to a message to its repo: an answer to a
    /// question, or a reply to the operator. A session that replies has the message, so
    /// it takes it too if nobody has.
    pub fn reply_from(
        &self,
        sender: &Sender,
        item: MessageId,
        text: String,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, Refusal> {
        let text = not_empty(text)?;
        let message = self.message_for(&sender.repo, item)?;
        if matches!(
            message.from,
            Author::Session {
                question: false,
                ..
            }
        ) {
            return Err(Refusal::NotAQuestion(item));
        }
        if message.reply.is_some() {
            return Err(Refusal::AlreadyClosed(item));
        }
        let taken = (!message.taken).then_some(Value::Taken { message: item });
        let values = taken.into_iter().chain([Value::Reply { item, text }]);
        Ok(self.by_session(sender, values, now))
    }

    fn message_for(&self, repo: &RepoName, id: MessageId) -> Result<&RepoMessage, Refusal> {
        let not_for = || Refusal::NotFor {
            item: id,
            repo: repo.clone(),
        };
        match self.repo_messages.get(&id) {
            Some(message) if message.to == *repo => Ok(message),
            Some(_) => Err(not_for()),
            None if self.messages.contains_key(&id) => Err(not_for()),
            None => Err(Refusal::UnknownMessage(id)),
        }
    }

    /// The messages to a repo that no session has taken, oldest first.
    pub fn untaken(&self, repo: &RepoName) -> impl Iterator<Item = Incoming> {
        incoming(&self.repo_messages, repo, |message| !message.taken)
    }

    /// What a repo took but still has to answer, oldest first: questions, and messages
    /// from the operator.
    pub fn unanswered(&self, repo: &RepoName) -> impl Iterator<Item = Incoming> {
        incoming(&self.repo_messages, repo, |m| m.taken && m.awaits_repo())
    }

    /// The repos that were ever heard from, most recent first.
    pub fn repos(&self) -> impl Iterator<Item = &RepoName> {
        self.repos.iter().rev()
    }
}

fn incoming(
    messages: &BTreeMap<MessageId, RepoMessage>,
    repo: &RepoName,
    wanted: impl Fn(&RepoMessage) -> bool,
) -> impl Iterator<Item = Incoming> {
    messages
        .iter()
        .filter(move |(_, message)| message.to == *repo && wanted(message))
        .map(|(id, message)| message.incoming(*id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 21, 11, minute, 0).unwrap()
    }

    fn repo(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    /// A session of the repo with the same name.
    fn of(name: &str) -> Sender {
        Sender {
            id: format!("session-{name}").parse().unwrap(),
            dir: format!("/projects/{name}"),
            repo: repo(name),
        }
    }

    impl Bus {
        fn asks(&mut self, from: &str, to: &str) -> MessageId {
            let to = Some(repo(to));
            self.sent(self.ask(&of(from), to, "Which port?".into(), vec![], at(0)))
        }

        fn says(&mut self, from: &str, to: &str) -> MessageId {
            self.sent(self.say(&of(from), Some(repo(to)), "Done".into(), at(0)))
        }

        fn writes(&mut self, to: &str) -> MessageId {
            self.sent(self.write_to(repo(to), "Hello".into(), at(0)))
        }

        fn takes(&mut self, by: &str, message: MessageId) {
            self.apply(self.take(&of(by), message, at(1)).unwrap());
        }

        fn untaken_ids(&self, to: &str) -> Vec<MessageId> {
            self.untaken(&repo(to)).map(|m| m.id).collect()
        }

        fn unanswered_ids(&self, to: &str) -> Vec<MessageId> {
            self.unanswered(&repo(to)).map(|m| m.id).collect()
        }
    }

    fn answered(by: &str, reply: &str) -> Result<Answer, Refusal> {
        Ok(Answer::Answered {
            by: repo(by),
            reply: reply.into(),
        })
    }

    #[test]
    fn messages_to_a_repo_never_wait_for_the_operator() {
        let mut bus = Bus::default();
        let ids = [
            bus.asks("a", "b"),
            bus.says("a", "b"),
            bus.writes("b"),
            bus.asks("b", "a"),
        ];
        assert_eq!(ids.map(|id| id.to_string()), ["1", "2", "3", "4"]);
        bus.apply(bus.reply(ids[0], "5839".into(), at(1)).unwrap());

        let view = bus.view(&Utc);
        assert_eq!((view.waiting, view.later), (vec![], vec![]));
        assert_eq!(view.history, []);
        assert!(view.sessions.iter().all(|s| s.status.is_none()));
        assert!(view.sessions.iter().all(|s| s.waiting == 0));
        assert_eq!(view.messages.len(), 4);
    }

    #[test]
    fn messages_are_taken_once_and_oldest_first() {
        let mut bus = Bus::default();
        let (question, status, message) = (bus.asks("a", "b"), bus.says("a", "b"), bus.writes("b"));
        let elsewhere = bus.asks("b", "a");
        assert_eq!(bus.untaken_ids("b"), [question, status, message]);
        assert_eq!(bus.unanswered_ids("b"), [], "not taken yet");

        bus.takes("b", question);
        assert_eq!(bus.untaken_ids("b"), [status, message]);
        assert_eq!(
            bus.take(&of("b"), question, at(2)),
            Err(Refusal::AlreadyTaken(question))
        );
        bus.takes("b", status);
        bus.takes("b", message);
        assert_eq!(bus.untaken_ids("b"), []);
        assert_eq!(
            bus.unanswered_ids("b"),
            [question, message],
            "a status asks nothing"
        );
        assert_eq!(bus.untaken_ids("a"), [elsewhere]);

        bus.apply(
            bus.reply_from(&of("b"), question, "80".into(), at(2))
                .unwrap(),
        );
        assert_eq!(bus.unanswered_ids("b"), [message]);
        bus.apply(
            bus.reply_from(&of("b"), message, "Done".into(), at(2))
                .unwrap(),
        );
        assert_eq!(bus.unanswered_ids("b"), []);
    }

    #[test]
    fn a_question_is_answered_by_the_repo_it_is_for_or_by_the_operator() {
        let mut bus = Bus::default();
        let (one, two) = (bus.asks("a", "b"), bus.asks("a", "b"));
        assert_eq!(bus.answer_to(one), Ok(Answer::Open { later: false }));
        for other in ["a", "c"] {
            assert_eq!(
                bus.reply_from(&of(other), one, "80".into(), at(1)),
                Err(Refusal::NotFor {
                    item: one,
                    repo: repo(other)
                })
            );
        }
        bus.apply(bus.reply_from(&of("b"), one, "5839".into(), at(1)).unwrap());
        bus.apply(bus.reply(two, "Mine".into(), at(1)).unwrap());
        assert_eq!(bus.answer_to(one), answered("b", "5839"));
        let by_operator = Answer::Closed {
            reply: Some("Mine".into()),
        };
        assert_eq!(bus.answer_to(two), Ok(by_operator));
    }

    #[test]
    fn the_first_answer_stands() {
        let mut bus = Bus::default();
        let id = bus.asks("a", "b");
        let late = [
            bus.reply(id, "Late".into(), at(2)).unwrap(),
            bus.reply_from(&of("b"), id, "Late".into(), at(2)).unwrap(),
        ];
        bus.apply(bus.reply_from(&of("b"), id, "First".into(), at(1)).unwrap());
        let refused = Err(Refusal::AlreadyClosed(id));
        assert_eq!(bus.reply(id, "Late".into(), at(2)), refused);
        assert_eq!(bus.reply_from(&of("b"), id, "Late".into(), at(2)), refused);
        bus.apply(late.concat());
        assert_eq!(bus.answer_to(id), answered("b", "First"));
    }

    #[test]
    fn a_session_can_reply_to_the_operator_once() {
        let mut bus = Bus::default();
        let id = bus.writes("b");
        assert!(!bus.view(&Utc).messages[0].open, "nothing needs an answer");
        bus.apply(bus.reply_from(&of("b"), id, "On it".into(), at(1)).unwrap());

        let message = &bus.view(&Utc).messages[0];
        let reply = message.reply.as_ref().unwrap();
        assert_eq!(
            (&reply.from, reply.text.as_str()),
            (&Some(repo("b")), "On it")
        );
        assert_eq!(
            bus.reply_from(&of("b"), id, "Again".into(), at(1)),
            Err(Refusal::AlreadyClosed(id))
        );
    }

    #[test]
    fn a_reply_takes_a_message_that_nobody_took() {
        let mut bus = Bus::default();
        let id = bus.asks("a", "b");
        bus.apply(bus.reply_from(&of("b"), id, "80".into(), at(1)).unwrap());
        assert_eq!(bus.untaken_ids("b"), []);
    }

    #[test]
    fn a_question_the_operator_answered_first_still_reaches_the_repo() {
        let mut bus = Bus::default();
        let id = bus.asks("a", "b");
        let wants = |bus: &Bus| bus.untaken(&repo("b")).next().unwrap().wants;
        assert_eq!(wants(&bus), Wants::Answer);
        bus.apply(bus.reply(id, "80".into(), at(1)).unwrap());
        assert_eq!(wants(&bus), Wants::Answered("80".into()));
        bus.takes("b", id);
        assert_eq!(bus.unanswered_ids("b"), []);
    }

    #[test]
    fn a_message_keeps_the_repo_it_was_sent_from() {
        let mut bus = Bus::default();
        bus.asks("a", "b");
        let moved = Sender {
            repo: repo("c"),
            ..of("a")
        };
        bus.apply(bus.arrive(&moved, at(1)));
        assert_eq!(bus.view(&Utc).messages[0].from, Some(repo("a")));
        assert_eq!(bus.arrive(&moved, at(1)), [], "nothing new");
        let repos: Vec<_> = bus.repos().collect();
        assert_eq!(repos, [&repo("c"), &repo("a")], "b was never heard from");
    }

    #[test]
    fn each_refusal_has_its_own_error() {
        let mut bus = Bus::default();
        let (question, status, message) = (bus.asks("a", "b"), bus.says("a", "b"), bus.writes("b"));
        let b = of("b");
        let to_operator = [
            bus.sent(bus.ask(&b, None, "Merge?".into(), vec![], at(0))),
            bus.sent(bus.say(&b, None, "Building".into(), at(0))),
        ];
        let unknown = to_operator[1].next();
        let reply = |by: &Sender, id| bus.reply_from(by, id, "x".into(), at(1));

        assert_eq!(
            bus.write_to(repo("b"), " ".into(), at(1)),
            Err(Refusal::EmptyText)
        );
        assert_eq!(
            bus.reply_from(&b, question, "".into(), at(1)),
            Err(Refusal::EmptyText)
        );
        for id in to_operator {
            let refused = Err(Refusal::NotFor {
                item: id,
                repo: repo("b"),
            });
            assert_eq!(reply(&b, id), refused);
            assert_eq!(bus.take(&b, id, at(1)), refused);
        }
        assert_eq!(reply(&b, unknown), Err(Refusal::UnknownMessage(unknown)));
        assert_eq!(
            bus.take(&b, unknown, at(1)),
            Err(Refusal::UnknownMessage(unknown))
        );
        assert!(matches!(
            bus.take(&of("a"), question, at(1)),
            Err(Refusal::NotFor { .. })
        ));
        assert_eq!(reply(&b, status), Err(Refusal::NotAQuestion(status)));
        assert_eq!(
            bus.reply(status, "x".into(), at(1)),
            Err(Refusal::NotAQuestion(status))
        );
        assert_eq!(
            bus.reply(message, "x".into(), at(1)),
            Err(Refusal::OwnMessage(message))
        );
        for id in [status, message] {
            assert_eq!(bus.answer_to(id), Err(Refusal::NotAQuestion(id)));
        }
        for id in [question, status, message] {
            assert_eq!(bus.read(id, at(1)), Err(Refusal::ForARepo(id)));
            assert_eq!(bus.later(id, true, at(1)), Err(Refusal::ForARepo(id)));
            assert_eq!(bus.file(id, 0), Err(Refusal::UnknownFile(id)));
        }
    }
}
