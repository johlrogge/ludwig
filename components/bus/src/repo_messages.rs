//! Messages to a repo, from the operator, from Ludwig itself or from a session of any repo:
//! who may take one, and who may answer it.

use std::collections::BTreeMap;

use attachment::Attachment;
use chrono::{DateTime, Utc};
use issue::IssueNumber;
use serde::{Deserialize, Serialize};

use crate::{
    Answer, Bus, Fact, MessageId, Refusal, RepoName, SessionId, Source, Speaker, Subject, Value,
    not_empty,
};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RepoMessage {
    pub from: Author,
    pub to: RepoName,
    pub at: DateTime<Utc>,
    pub text: String,
    pub files: Vec<Attachment>,
    /// The session that took it, if one has.
    pub taken_by: Option<SessionId>,
    pub reply: Option<RepoReply>,
    /// An issue of the sending repo; for the operator's message, of the receiving one.
    pub issue: Option<IssueNumber>,
    /// Whether a reply is wanted, of a message from the operator or Ludwig.
    pub replies: Replies,
}

/// Whether a message from Ludwig wants a reply: one that only tells wants none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Replies {
    #[default]
    Wanted,
    Unwanted,
}

impl Replies {
    // newtype: serde's skip_serializing_if takes a function that answers a bool
    pub fn is_wanted(&self) -> bool {
        *self == Replies::Wanted
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Author {
    Operator,
    /// Ludwig itself, such as when it checks that a session hears it. Never the operator.
    Ludwig,
    Session {
        id: SessionId,
        from: Origin,
        question: bool,
    },
}

/// Where a session worked when it sent something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Origin {
    pub repo: RepoName,
    /// Whether that is proven, and not only what the session says.
    pub proven: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RepoReply {
    /// `None` for the operator.
    pub from: Option<Origin>,
    pub at: DateTime<Utc>,
    pub text: String,
}

impl Author {
    /// The operator and Ludwig want to hear when their message is acted on.
    fn wants_reply(&self) -> bool {
        matches!(self, Author::Operator | Author::Ludwig)
    }
}

impl RepoReply {
    /// The operator's own always is.
    pub fn is_proven(&self) -> bool {
        self.from.as_ref().is_none_or(|from| from.proven)
    }
}

impl RepoMessage {
    pub fn new(
        from: Author,
        to: RepoName,
        at: DateTime<Utc>,
        text: String,
        issue: Option<IssueNumber>,
    ) -> Self {
        Self {
            from,
            to,
            at,
            text,
            files: Vec::new(),
            taken_by: None,
            reply: None,
            issue,
            replies: Replies::Wanted,
        }
    }

    /// The sending repo, or `None` for the operator and Ludwig.
    pub fn sender(&self) -> Option<&RepoName> {
        match &self.from {
            Author::Operator | Author::Ludwig => None,
            Author::Session { from, .. } => Some(&from.repo),
        }
    }

    /// Whether it is proven who sent it. The operator's own always is, and Ludwig's.
    pub fn is_proven(&self) -> bool {
        match &self.from {
            Author::Operator | Author::Ludwig => true,
            Author::Session { from, .. } => from.proven,
        }
    }

    pub fn is_question(&self) -> bool {
        matches!(self.from, Author::Session { question: true, .. })
    }

    pub fn is_taken(&self) -> bool {
        self.taken_by.is_some()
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
                    amended: false,
                },
                Some(Origin { repo, proven }) => Answer::Answered {
                    by: repo,
                    proven,
                    reply: reply.text.clone(),
                },
            },
        })
    }

    /// Whether the receiving repo still owes a reply.
    fn awaits_repo(&self) -> bool {
        let wanted = self.from.wants_reply() && self.replies.is_wanted();
        self.reply.is_none() && (self.is_question() || wanted)
    }

    fn incoming(&self, id: MessageId) -> Incoming {
        let wants = match (&self.from, &self.reply) {
            (Author::Operator | Author::Ludwig, None) if self.replies.is_wanted() => Wants::Reply,
            (Author::Session { question: true, .. }, None) => Wants::Answer,
            (Author::Session { question: true, .. }, Some(reply)) => {
                Wants::Answered(reply.text.clone())
            }
            (Author::Operator | Author::Ludwig, _) | (Author::Session { .. }, _) => Wants::Nothing,
        };
        Incoming {
            id,
            from: self.sender().cloned(),
            ludwig: self.from == Author::Ludwig,
            proven: self.is_proven(),
            text: self.text.clone(),
            files: self.files.iter().map(|file| file.name.clone()).collect(),
            wants,
        }
    }
}

/// A message as the receiving repo gets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incoming {
    pub id: MessageId,
    /// `None` for the operator, and for Ludwig.
    pub from: Option<RepoName>,
    /// From Ludwig itself, not from the operator. A daemon from before sends none.
    #[serde(default)]
    pub ludwig: bool,
    /// Whether that is proven, and not only what the sender says.
    pub proven: bool,
    pub text: String,
    /// The names of its files, as they were given.
    pub files: Vec<String>,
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
    /// It is from the operator or Ludwig, who want to hear when it is acted on.
    Reply,
    /// It is a status, or it has its reply.
    Nothing,
}

impl Bus {
    /// The facts that record a message from the operator to a repo, and its id. `issue` is
    /// one of that repo.
    pub fn write_to(
        &self,
        repo: RepoName,
        text: String,
        issue: Option<IssueNumber>,
        now: DateTime<Utc>,
    ) -> Result<(MessageId, Vec<Fact>), Refusal> {
        let text = not_empty(text)?;
        let id = self.next_id();
        let replies = Replies::Wanted;
        let value = Value::Message {
            id,
            text,
            issue,
            replies,
        };
        let fact = self.fact(Subject::Repo { repo }, value, now, Source::Operator);
        Ok((id, vec![fact]))
    }

    /// The facts that record a message from Ludwig itself to a repo, and its id; the text
    /// may name that id. It wants a reply, as the operator's do, and never passes for his.
    pub fn ludwig_writes_to(
        &self,
        repo: RepoName,
        text: impl FnOnce(MessageId) -> String,
        now: DateTime<Utc>,
    ) -> Result<(MessageId, Vec<Fact>), Refusal> {
        self.ludwig_message(repo, text, Replies::Wanted, now)
    }

    /// The same for a message from Ludwig that only tells, and wants no reply: it is done
    /// with once a session has taken it.
    pub fn ludwig_tells(
        &self,
        repo: RepoName,
        text: impl FnOnce(MessageId) -> String,
        now: DateTime<Utc>,
    ) -> Result<(MessageId, Vec<Fact>), Refusal> {
        self.ludwig_message(repo, text, Replies::Unwanted, now)
    }

    fn ludwig_message(
        &self,
        repo: RepoName,
        text: impl FnOnce(MessageId) -> String,
        replies: Replies,
        now: DateTime<Utc>,
    ) -> Result<(MessageId, Vec<Fact>), Refusal> {
        let id = self.next_id();
        let text = not_empty(text(id))?;
        let value = Value::Message {
            id,
            text,
            issue: None,
            replies,
        };
        let fact = self.fact(Subject::Repo { repo }, value, now, Source::Ludwig);
        Ok((id, vec![fact]))
    }

    /// Whether a session of the receiving repo has taken the message.
    pub fn is_taken(&self, message: MessageId) -> bool {
        self.repo_messages
            .get(&message)
            .is_some_and(RepoMessage::is_taken)
    }

    /// When the oldest message to the repo that no session has taken was sent.
    pub fn untaken_since(&self, repo: &RepoName) -> Option<DateTime<Utc>> {
        let untaken = self.repo_messages.values();
        let untaken = untaken.filter(|message| message.to == *repo && !message.is_taken());
        untaken.map(|message| message.at).min()
    }

    /// The messages to the repo that wait for it, oldest first: untaken, or taken and owing
    /// a reply. Ludwig's own checks aside, which are no work.
    pub fn owed_by(&self, repo: &RepoName) -> Vec<MessageId> {
        let owed = self.repo_messages.iter().filter(|(_, message)| {
            let waits = !message.is_taken() || message.awaits_repo();
            message.to == *repo && message.from != Author::Ludwig && waits
        });
        owed.map(|(id, _)| *id).collect()
    }

    /// The facts that record that a session has got a message to its repo.
    pub fn take(
        &self,
        speaker: &Speaker,
        message: MessageId,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, Refusal> {
        // A session that takes it again didn't hear that it had: it still has it.
        match &self.message_for(speaker.repo(), message)?.taken_by {
            None => Ok(self.by_session(speaker, [Value::Taken { message }], now)),
            Some(session) if *session == speaker.who().id => Ok(Vec::new()),
            Some(_) => Err(Refusal::AlreadyTaken(message)),
        }
    }

    /// The facts that record a session's reply to a message to its repo: an answer to a
    /// question, or a reply to the operator. A session that replies has the message, so
    /// it takes it too if nobody has.
    pub fn reply_from(
        &self,
        speaker: &Speaker,
        item: MessageId,
        text: String,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, Refusal> {
        let text = not_empty(text)?;
        let message = self.message_for(speaker.repo(), item)?;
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
        let taken = (!message.is_taken()).then_some(Value::Taken { message: item });
        let values = taken.into_iter().chain([Value::Reply {
            item,
            text,
            key: None,
        }]);
        Ok(self.by_session(speaker, values, now))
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

    /// The messages to the speaker's repo that no session has taken, oldest first.
    pub fn untaken(&self, speaker: &Speaker) -> impl Iterator<Item = Incoming> {
        incoming(&self.repo_messages, speaker.repo(), |message| {
            !message.is_taken()
        })
    }

    /// What the speaker's repo took but still has to answer, oldest first: questions, and
    /// messages from the operator.
    pub fn unanswered(&self, speaker: &Speaker) -> impl Iterator<Item = Incoming> {
        incoming(&self.repo_messages, speaker.repo(), |m| {
            m.is_taken() && m.awaits_repo()
        })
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
    use crate::Ask;
    use crate::{Door, Sender};
    use attachment::{ContentHash, FileKind};
    use chrono::TimeZone;

    fn at(minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 21, 11, minute, 0).unwrap()
    }

    fn repo(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    /// A session of the repo with the same name.
    fn of(name: &str) -> Speaker {
        through(&Door::Shared, name, name)
    }

    /// The same, through the repo's own door.
    fn started(name: &str) -> Speaker {
        through(&Door::Of(repo(name)), name, name)
    }

    fn through(door: &Door, session: &str, of: &str) -> Speaker {
        let claim = Sender {
            id: format!("session-{session}").parse().unwrap(),
            dir: format!("/projects/{of}"),
            repo: repo(of),
        };
        door.admit(claim, &Bus::default()).unwrap()
    }

    impl Bus {
        fn asks(&mut self, from: &str, to: &str) -> MessageId {
            let to = Some(repo(to));
            self.sent(self.ask(&of(from), Ask::new(to, "Which port?"), vec![], at(0)))
        }

        fn says(&mut self, from: &str, to: &str) -> MessageId {
            self.sent(self.say(&of(from), Some(repo(to)), "Done".into(), None, at(0)))
        }

        fn writes(&mut self, to: &str) -> MessageId {
            self.sent(self.write_to(repo(to), "Hello".into(), None, at(0)))
        }

        fn takes(&mut self, by: &str, message: MessageId) {
            self.apply(self.take(&of(by), message, at(1)).unwrap());
        }

        fn untaken_ids(&self, to: &str) -> Vec<MessageId> {
            self.untaken(&of(to)).map(|m| m.id).collect()
        }

        fn unanswered_ids(&self, to: &str) -> Vec<MessageId> {
            self.unanswered(&of(to)).map(|m| m.id).collect()
        }
    }

    fn answered(by: &str, reply: &str) -> Result<Answer, Refusal> {
        Ok(Answer::Answered {
            by: repo(by),
            proven: false,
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

        let view = bus.view(&Utc, &Default::default());
        assert_eq!((view.waiting, view.later), (vec![], vec![]));
        assert_eq!(view.history, []);
        assert!(view.sessions.iter().all(|s| s.status.is_none()));
        assert!(view.sessions.iter().all(|s| s.waiting == 0));
        assert_eq!(view.messages.len(), 4);
    }

    #[test]
    fn a_message_from_ludwig_that_only_tells_wants_no_reply() {
        let mut bus = Bus::default();
        let (told, facts) = bus
            .ludwig_tells(repo("b"), |_| "Pushed to origin: develop.".into(), at(3))
            .unwrap();
        assert_eq!(facts[0].source(), &Source::Ludwig);
        let line = facts[0].to_line().unwrap();
        assert!(line.contains(r#""replies":"unwanted""#), "{line}");
        bus.apply(facts);
        let incoming: Vec<_> = bus.untaken(&of("b")).collect();
        let [one] = &incoming[..] else {
            panic!("{incoming:?}");
        };
        assert_eq!((one.id, one.ludwig), (told, true));
        assert_eq!(one.wants, Wants::Nothing);
        bus.takes("b", told);
        assert_eq!(bus.unanswered(&of("b")).count(), 0, "done with once taken");

        let (asks, facts) = bus
            .ludwig_writes_to(repo("b"), |_| "x".into(), at(4))
            .unwrap();
        let line = facts[0].to_line().unwrap();
        assert!(!line.contains("replies"), "as lines from before: {line}");
        bus.apply(facts);
        bus.takes("b", asks);
        assert_eq!(bus.unanswered(&of("b")).count(), 1);
    }

    #[test]
    fn a_message_from_ludwig_wants_a_reply_and_never_passes_for_the_operator() {
        let mut bus = Bus::default();
        let earlier = bus.writes("b");
        bus.takes("b", earlier);
        assert_eq!(bus.untaken_since(&repo("b")), None);
        let (ping, facts) = bus
            .ludwig_writes_to(repo("b"), |id| format!("Reply to {id}"), at(3))
            .unwrap();
        assert_eq!(facts[0].source(), &Source::Ludwig);
        bus.apply(facts.clone());
        let incoming: Vec<_> = bus.untaken(&of("b")).collect();
        let [one] = &incoming[..] else {
            panic!("{incoming:?}");
        };
        assert_eq!((one.id, one.from.clone(), one.ludwig), (ping, None, true));
        assert_eq!((one.proven, one.wants.clone()), (true, Wants::Reply));
        assert_eq!(one.text, format!("Reply to {ping}"));
        assert_eq!(bus.untaken_since(&repo("b")), Some(at(3)));
        assert!(!bus.is_taken(ping));
        let view = bus.view(&Utc, &Default::default());
        let shown = view
            .messages
            .iter()
            .map(|m| (m.id, m.ludwig, m.from.clone()));
        let shown: Vec<_> = shown.collect();
        assert_eq!(shown, [(ping, true, None), (earlier, false, None)]);
        assert_eq!(
            bus.reply(ping, "ok".into(), at(4)),
            Err(Refusal::NotAQuestion(ping)),
            "the operator doesn't answer for the repo"
        );
        bus.takes("b", ping);
        assert!(bus.is_taken(ping));
        assert_eq!(bus.unanswered_ids("b"), [earlier, ping]);
        bus.apply(bus.reply_from(&of("b"), ping, "ok".into(), at(5)).unwrap());
        assert_eq!(bus.unanswered_ids("b"), [earlier]);
        let replayed = Bus::replay(facts);
        let again: Vec<_> = replayed.untaken(&of("b")).map(|m| m.ludwig).collect();
        assert_eq!(again, [true], "the log has it from Ludwig");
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
        let other = through(&Door::Shared, "b2", "b");
        assert_eq!(
            bus.take(&other, question, at(2)),
            Err(Refusal::AlreadyTaken(question))
        );
        // The session that took it may not have heard: taking it again records nothing.
        assert_eq!(bus.take(&of("b"), question, at(2)), Ok(vec![]));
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
        assert_eq!(
            bus.answer_to(&of("a"), one),
            Ok(Answer::Open { later: false })
        );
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
        assert_eq!(bus.answer_to(&of("a"), one), answered("b", "5839"));
        let by_operator = Answer::Closed {
            reply: Some("Mine".into()),
            amended: false,
        };
        assert_eq!(bus.answer_to(&of("a"), two), Ok(by_operator));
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
        assert_eq!(bus.answer_to(&of("a"), id), answered("b", "First"));
    }

    #[test]
    fn a_session_can_reply_to_the_operator_once() {
        let mut bus = Bus::default();
        let id = bus.writes("b");
        assert!(
            !bus.view(&Utc, &Default::default()).messages[0].open,
            "nothing needs an answer"
        );
        bus.apply(bus.reply_from(&of("b"), id, "On it".into(), at(1)).unwrap());

        let message = &bus.view(&Utc, &Default::default()).messages[0];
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
        let wants = |bus: &Bus| bus.untaken(&of("b")).next().unwrap().wants;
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
        let moved = through(&Door::Shared, "a", "c");
        bus.apply(bus.arrive(&moved, at(1)));
        assert_eq!(
            bus.view(&Utc, &Default::default()).messages[0].from,
            Some(repo("a"))
        );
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
            bus.sent(bus.ask(&b, Ask::new(None, "Merge?"), vec![], at(0))),
            bus.sent(bus.say(&b, None, "Building".into(), None, at(0))),
        ];
        let unknown = to_operator[1].next();
        let reply = |by: &Speaker, id| bus.reply_from(by, id, "x".into(), at(1));

        assert_eq!(
            bus.write_to(repo("b"), " ".into(), None, at(1)),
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
            assert_eq!(bus.answer_to(&of("a"), id), Err(Refusal::NotAQuestion(id)));
        }
        for id in [question, status, message] {
            assert_eq!(bus.read(id, at(1)), Err(Refusal::ForARepo(id)));
            assert_eq!(bus.later(id, true, at(1)), Err(Refusal::ForARepo(id)));
            assert_eq!(bus.file(id, 0), Err(Refusal::UnknownFile(id)));
        }
    }

    #[test]
    fn what_came_through_a_repos_own_door_is_proven() {
        for (speaks, proven) in [(started as fn(&str) -> Speaker, true), (of, false)] {
            let mut bus = Bus::default();
            let ask = bus.ask(&speaks("a"), Ask::new(Some(repo("b")), "?"), vec![], at(0));
            let to_repo = bus.sent(ask);
            bus.sent(bus.ask(&speaks("a"), Ask::new(None, "?"), vec![], at(0)));
            assert_eq!(bus.untaken(&of("b")).next().unwrap().proven, proven);
            bus.apply(
                bus.reply_from(&speaks("b"), to_repo, "80".into(), at(1))
                    .unwrap(),
            );
            let view = bus.view(&Utc, &Default::default());
            assert_eq!(view.waiting[0].proven, proven);
            assert_eq!(view.messages[0].proven, proven);
            assert_eq!(view.messages[0].reply.as_ref().unwrap().proven, proven);
            let answered = Answer::Answered {
                by: repo("b"),
                proven,
                reply: "80".into(),
            };
            assert_eq!(bus.answer_to(&of("a"), to_repo), Ok(answered));
        }
    }

    #[test]
    fn what_the_operator_sends_is_never_in_doubt() {
        let mut bus = Bus::default();
        let question = bus.asks("a", "b");
        bus.writes("b");
        bus.apply(bus.reply(question, "80".into(), at(1)).unwrap());
        let messages = bus.view(&Utc, &Default::default()).messages;
        assert!(messages[0].proven && !messages[1].proven);
        assert!(messages[1].reply.as_ref().unwrap().proven);
    }

    #[test]
    fn a_claim_does_not_rename_what_is_proven() {
        let mut bus = Bus::default();
        let question = bus.sent(bus.ask(&started("a"), Ask::new(None, "?"), vec![], at(0)));
        let posing = through(&Door::Shared, "a", "c");
        bus.apply(bus.arrive(&posing, at(1)));
        let item = &bus.view(&Utc, &Default::default()).waiting[0];
        assert_eq!((&*item.item.session, item.proven), ("a", true));
        assert!(bus.answer_to(&of("a"), question).is_ok());
        assert!(bus.answer_to(&of("c"), question).is_err());
    }

    #[test]
    fn an_answer_is_for_the_repo_that_asked() {
        let mut bus = Bus::default();
        let to_operator = bus.sent(bus.ask(&of("a"), Ask::new(None, "?"), vec![], at(0)));
        for item in [bus.asks("a", "b"), to_operator] {
            for other in ["b", "c"] {
                let refused = Refusal::NotFrom {
                    item,
                    repo: repo(other),
                };
                assert_eq!(bus.answer_to(&of(other), item), Err(refused));
            }
            let another_session = through(&Door::Shared, "x", "a");
            assert!(bus.answer_to(&another_session, item).is_ok());
        }
    }

    #[test]
    fn files_are_for_the_repos_that_a_message_is_from_and_to() {
        let mut bus = Bus::default();
        let file = Attachment {
            name: "a.md".into(),
            kind: FileKind::Text,
            hash: ContentHash::of(b"a"),
        };
        let mut ask = |to| {
            let files = vec![file.clone()];
            bus.sent(bus.ask(&of("a"), Ask::new(to, "?"), files, at(0)))
        };
        let (to_repo, to_operator) = (ask(Some(repo("b"))), ask(None));
        for (by, item, allowed) in [
            ("a", to_repo, true),
            ("b", to_repo, true),
            ("c", to_repo, false),
            ("a", to_operator, true),
            ("b", to_operator, false),
        ] {
            let not_a_party = Refusal::NotAParty {
                item,
                repo: repo(by),
            };
            let expected = if allowed {
                Ok(std::slice::from_ref(&file))
            } else {
                Err(not_a_party)
            };
            assert_eq!(bus.files(&of(by), item), expected, "{by} {item}");
        }
    }
}
