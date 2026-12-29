//! The operator amends an answer he gave: the question keeps it, with what it was, and the
//! repo that asked hears of it in a message from him, which wants a reply.

use chrono::{DateTime, Utc};

use crate::parts::Given;
use crate::{
    BadParts, Bus, Fact, Kind, LONGEST_ANSWER, Message, MessageId, PartNo, Refusal, RepoName,
    Source, Subject, Value, not_empty, text,
};

/// The most characters of the question that the notice quotes, to tell which it is.
const QUOTED: usize = 60;

impl Bus {
    /// The facts that record a new text for the operator's answer to a part of a question
    /// to him, at most [`LONGEST_ANSWER`] characters; a question in one part has only the
    /// part 1. With it goes his message to the repo that asked, which says what it was and
    /// wants a reply. It neither reopens the question nor moves it in the history.
    pub fn amend(
        &self,
        item: MessageId,
        part: PartNo,
        text: String,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, Refusal> {
        let text = not_empty(text)?;
        if text.chars().count() > LONGEST_ANSWER {
            return Err(BadParts::AnswerTooLong(part).into());
        }
        if self.repo_messages.contains_key(&item) {
            return Err(Refusal::AmendsOnlyOwn(item));
        }
        let (message, _) = self.item(item)?;
        let asked = match &message.kind {
            Kind::Question { asked, .. } => asked,
            Kind::Document { .. } | Kind::Status => return Err(Refusal::AmendsNoDocument(item)),
        };
        let given = asked.amendable(item, part, &text)?;
        let repo = self.repo_of(message).ok_or(Refusal::UnknownAsker(item))?;
        let notice = self.next_id();
        let told = Value::Message {
            id: notice,
            text: notice_text(item, part, message, given, &text),
            issue: message.issue,
            replies: crate::Replies::Wanted,
        };
        let amended = Value::Amended {
            item,
            part,
            text,
            notice,
        };
        let repo = Subject::Repo { repo: repo.clone() };
        Ok(vec![
            self.by_operator(&message.session, amended, now),
            self.fact(repo, told, now, Source::Operator),
        ])
    }

    /// Whether the operator can amend the answer to this part of the message, if it has one:
    /// only when the repo that asked is known, which hears of it.
    pub(crate) fn amendable(&self, message: &Message, given: Option<&Given>) -> bool {
        given.is_some() && self.asker(message).is_some()
    }

    fn asker<'a>(&'a self, message: &'a Message) -> Option<&'a RepoName> {
        match message.kind {
            Kind::Question { .. } => self.repo_of(message),
            Kind::Document { .. } | Kind::Status => None,
        }
    }
}

/// What the repo is told: which answer, the new text, and the one before.
fn notice_text(
    item: MessageId,
    part: PartNo,
    message: &Message,
    given: &Given,
    text: &str,
) -> String {
    let part = if message.kind.in_parts() {
        format!(" part {part}")
    } else {
        String::new()
    };
    let question = start_of(&message.text);
    format!(
        "Amended answer to {item}{part} (\"{question}\"):\n\n{text}\n\nIt was:\n\n{}\n\nIf you \
         acted on the earlier answer, say in your reply what you did about it.",
        given.text
    )
}

/// The start of a text, on one line, cut to [`QUOTED`] characters with "…".
fn start_of(question: &str) -> String {
    let line = text::one_line(question).unwrap_or_default();
    if line.chars().count() <= QUOTED {
        return line;
    }
    let cut: String = line.chars().take(QUOTED - 1).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Answer, Ask, Door, Filled, GivenPart, OpenPart, Parts, Sender, Speaker, Wants};
    use chrono::TimeZone;

    fn at(minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 21, 11, minute, 0).unwrap()
    }

    fn of(name: &str) -> Speaker {
        let claim = Sender {
            id: format!("session-{name}").parse().unwrap(),
            dir: format!("/projects/{name}"),
            repo: name.parse().unwrap(),
        };
        Door::Shared.admit(claim, &Bus::default()).unwrap()
    }

    fn no(n: &str) -> PartNo {
        n.parse().unwrap()
    }

    impl Bus {
        fn asked_in_parts(&mut self, by: &str) -> MessageId {
            let parts = ["Who is it for?", "Which port?"];
            let parts = parts.map(|t| (t.to_owned(), vec![])).into();
            let ask = Ask {
                parts: Parts::new(vec![], parts).unwrap(),
                ..Ask::new(None, "Vision questions")
            };
            self.sent(self.ask(&of(by), ask, vec![], at(0)))
        }

        fn answered(&mut self, item: MessageId, part: &str, text: &str, minute: u32) {
            let filled = Filled::new(vec![(no(part), text.into())]).unwrap();
            self.apply(self.answer(item, filled, at(minute)).unwrap());
        }

        fn shown_by(&mut self, by: &Speaker) -> MessageId {
            let file = attachment::Attachment {
                name: "a.md".into(),
                kind: attachment::FileKind::Text,
                hash: attachment::ContentHash::of(b"a"),
            };
            self.sent(self.show(by, String::new(), vec![file], None, at(0)))
        }

        fn amended(&mut self, item: MessageId, part: &str, text: &str, minute: u32) {
            self.apply(self.amend(item, no(part), text.into(), at(minute)).unwrap());
        }
    }

    #[test]
    fn an_amendment_is_written_the_way_it_is_read() {
        let line = r#"["session-a",{"t":"Amended","v":{"item":12,"part":1,"text":"0.3.0","notice":13}},"2026-12-21T11:13:00Z","operator","Assert"]"#;
        let fact = Fact::from_line(line).unwrap();
        assert_eq!(fact.to_line().unwrap(), line);
        assert_eq!(
            fact.value(),
            &Value::Amended {
                item: "12".parse().unwrap(),
                part: PartNo::FIRST,
                text: "0.3.0".into(),
                notice: "13".parse().unwrap(),
            }
        );
    }

    #[test]
    fn a_question_in_parts_keeps_what_each_answer_was() {
        let mut bus = Bus::default();
        let id = bus.asked_in_parts("a");
        bus.answered(id, "2", "8080", 1);
        bus.amended(id, "2", "5839", 2);
        let given = |answer: &str, amended| GivenPart {
            part: no("2"),
            text: "Which port?".into(),
            answer: answer.into(),
            submit: 1,
            amended,
        };
        let open = OpenPart {
            part: no("1"),
            text: "Who is it for?".into(),
        };
        assert_eq!(
            bus.answer_to(&of("a"), id),
            Ok(Answer::Parts {
                given: vec![given("5839", true)],
                open: vec![open],
                later: false
            }),
            "still open, and no new submit"
        );
        assert!(bus.is_open_question(id));

        bus.answered(id, "1", "Joakim", 3);
        bus.amended(id, "2", "80", 4);
        let asked = bus.messages[&id].kind.asked().unwrap();
        let port = asked.given(no("2")).unwrap();
        let was: Vec<_> = port.was.iter().map(|e| (e.text.as_str(), e.at)).collect();
        assert_eq!(was, [("8080", at(1)), ("5839", at(2))]);
        assert_eq!(port.amended.map(|a| a.at), Some(at(4)));
        assert_eq!(port.submit, 1);
        assert_eq!(
            bus.history,
            [id],
            "it closed at the last answer, and stays there"
        );
        let view = bus.view(&Utc, &Default::default());
        assert_eq!(view.history[0].item.at, "21 Dec 11:03");
    }

    #[test]
    fn a_question_in_one_part_gives_the_latest_answer_and_says_it_was_amended() {
        let mut bus = Bus::default();
        let id = bus.sent(bus.ask(&of("a"), Ask::new(None, "Merge?"), vec![], at(0)));
        bus.apply(bus.reply(id, "Yes".into(), at(1)).unwrap());
        let facts = bus.amend(id, PartNo::FIRST, "No".into(), at(2)).unwrap();
        let lines: Vec<_> = facts.iter().map(|f| f.to_line().unwrap()).collect();
        assert_eq!(
            lines,
            [
                r#"["session-a",{"t":"Amended","v":{"item":1,"part":1,"text":"No","notice":2}},"2026-12-21T11:02:00Z","operator","Assert"]"#,
                r#"[{"repo":"a"},{"t":"Message","v":{"id":2,"text":"Amended answer to 1 (\"Merge?\"):\n\nNo\n\nIt was:\n\nYes\n\nIf you acted on the earlier answer, say in your reply what you did about it."}},"2026-12-21T11:02:00Z","operator","Assert"]"#,
            ]
        );
        bus.apply(facts);
        assert_eq!(
            bus.answer_to(&of("a"), id),
            Ok(Answer::Closed {
                reply: Some("No".into()),
                amended: true
            })
        );
    }

    #[test]
    fn the_notice_waits_for_the_repo_that_asked_until_it_replies() {
        let mut bus = Bus::default();
        let id = bus.asked_in_parts("a");
        bus.answered(id, "1", "Joakim", 1);
        let long = format!("Vision questions {}", "and more ".repeat(10));
        bus.messages.get_mut(&id).unwrap().text = long;
        bus.amended(id, "1", "Joakim, on his phone too", 2);
        let notice = id.next();
        let untaken: Vec<_> = bus.untaken(&of("a")).collect();
        assert_eq!(untaken.len(), 1);
        let told = &untaken[0];
        assert_eq!(
            (told.id, &told.from, &told.wants),
            (notice, &None, &Wants::Reply)
        );
        assert_eq!(
            told.text,
            "Amended answer to 1 part 1 (\"Vision questions and more and more and more and more and \
             mo…\"):\n\nJoakim, on his phone too\n\nIt was:\n\nJoakim\n\nIf you acted on the \
             earlier answer, say in your reply what you did about it."
        );
        assert_eq!(bus.untaken(&of("b")).count(), 0);

        bus.apply(bus.take(&of("a"), notice, at(3)).unwrap());
        let open: Vec<_> = bus.unanswered(&of("a")).map(|m| m.id).collect();
        assert_eq!(open, [notice]);
        bus.apply(
            bus.reply_from(&of("a"), notice, "Changed it".into(), at(4))
                .unwrap(),
        );
        assert_eq!(bus.unanswered(&of("a")).count(), 0);
    }

    #[test]
    fn only_the_operators_amendment_counts() {
        let mut bus = Bus::default();
        let id = bus.sent(bus.ask(&of("a"), Ask::new(None, "Merge?"), vec![], at(0)));
        bus.apply(bus.reply(id, "Yes".into(), at(1)).unwrap());
        let mut facts = bus.amend(id, PartNo::FIRST, "No".into(), at(2)).unwrap();
        let (subject, value, at, _, operation) = facts.remove(0).into_parts();
        bus.apply([Fact::new(subject, value, at, Source::Session, operation)]);
        let reply = Some("Yes".to_owned());
        let amended = false;
        assert_eq!(
            bus.answer_to(&of("a"), id),
            Ok(Answer::Closed { reply, amended })
        );
    }

    #[test]
    fn each_refusal_to_amend_has_its_own_error() {
        let mut bus = Bus::default();
        let id = bus.asked_in_parts("a");
        bus.answered(id, "1", "Joakim", 1);
        let amend =
            |bus: &Bus, item, part: &str, text: &str| bus.amend(item, no(part), text.into(), at(2));
        assert_eq!(amend(&bus, id, "1", " \n"), Err(Refusal::EmptyText));
        let long = "é".repeat(LONGEST_ANSWER + 1);
        let too_long = Err(BadParts::AnswerTooLong(no("1")).into());
        assert_eq!(amend(&bus, id, "1", &long), too_long);
        assert!(amend(&bus, id, "1", &"é".repeat(LONGEST_ANSWER)).is_ok());
        let refused = Err(Refusal::NotAnswered {
            item: id,
            part: no("2"),
        });
        assert_eq!(amend(&bus, id, "2", "80"), refused);
        let refused = Err(Refusal::UnknownPart {
            item: id,
            part: no("3"),
        });
        assert_eq!(amend(&bus, id, "3", "80"), refused);
        let refused = Err(Refusal::SameAnswer {
            item: id,
            part: no("1"),
        });
        assert_eq!(amend(&bus, id, "1", "Joakim"), refused);

        let document = bus.shown_by(&of("a"));
        bus.apply(bus.reply(document, "Nice".into(), at(1)).unwrap());
        let refused = Err(Refusal::AmendsNoDocument(document));
        assert_eq!(amend(&bus, document, "1", "Ugly"), refused);

        let to_b = Ask::new(Some("b".parse().unwrap()), "Port?");
        let to_b = bus.sent(bus.ask(&of("a"), to_b, vec![], at(1)));
        bus.apply(bus.reply(to_b, "80".into(), at(1)).unwrap());
        assert_eq!(
            amend(&bus, to_b, "1", "8080"),
            Err(Refusal::AmendsOnlyOwn(to_b))
        );

        let status = bus.sent(bus.say(&of("a"), None, "Done".into(), None, at(1)));
        let unknown = status.next();
        for item in [status, unknown] {
            assert_eq!(amend(&bus, item, "1", "x"), Err(Refusal::UnknownItem(item)));
        }
    }

    #[test]
    fn an_answer_to_a_session_of_no_known_repo_cant_be_amended() {
        let lines = [
            r#"["a",{"t":"Directory","v":"/projects/ludwig"},"2026-12-21T11:00:00Z","session","Assert"]"#,
            r#"["a",{"t":"Question","v":{"id":1,"text":"Merge?","files":[]}},"2026-12-21T11:00:00Z","session","Assert"]"#,
            r#"["a",{"t":"Reply","v":{"item":1,"text":"Yes"}},"2026-12-21T11:01:00Z","operator","Assert"]"#,
        ];
        let bus = Bus::replay(lines.map(|line| Fact::from_line(line).unwrap()));
        let id = "1".parse().unwrap();
        let refused = bus.amend(id, PartNo::FIRST, "No".into(), at(2));
        assert_eq!(refused, Err(Refusal::UnknownAsker(id)));
        let view = bus.view(&Utc, &Default::default());
        assert!(!view.history[0].parts[0].amendable);
    }
}
