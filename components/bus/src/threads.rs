//! What was said about a repo's issues: what waits for the operator, which repos the repo
//! waits for, and the operator's message that handed an issue over.

use std::collections::{BTreeMap, BTreeSet};

use issue::IssueNumber;

use crate::repo_messages::Author;
use crate::{Bus, Kind, MessageId, RepoName, State};

/// All of a repo's threads, and what is open for it besides.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Threads {
    /// Its questions and documents that wait for the operator, not those put off.
    pub for_you: usize,
    /// Of those, its questions.
    pub questions: usize,
    /// Messages to it that no session has taken.
    pub untaken: usize,
    /// Only the issues that something was said about.
    pub issues: BTreeMap<IssueNumber, Thread>,
}

/// What was said about one issue.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Thread {
    /// Its open questions and documents, put off or not.
    pub for_you: usize,
    /// The repos with an unanswered question from this one about it.
    pub waits_for: BTreeSet<RepoName>,
    /// The latest message from the operator about it that has no reply yet, and whether a
    /// session took it.
    pub asked: Option<(MessageId, bool)>,
}

impl Bus {
    pub fn threads(&self, repo: &RepoName) -> Threads {
        let mut issues: BTreeMap<IssueNumber, Thread> = BTreeMap::new();
        let mut for_you = 0;
        let mut questions = 0;
        for message in self.messages.values() {
            let Some(State::Open { later }) = message.kind.state() else {
                continue;
            };
            if self.repo_of(message) != Some(repo) {
                continue;
            }
            for_you += usize::from(!later);
            questions += usize::from(!later && matches!(message.kind, Kind::Question { .. }));
            if let Some(issue) = message.issue {
                issues.entry(issue).or_default().for_you += 1;
            }
        }
        let mut untaken = 0;
        for (id, message) in &self.repo_messages {
            let to_repo = message.to == *repo;
            untaken += usize::from(to_repo && !message.is_taken());
            let (Some(issue), None) = (message.issue, &message.reply) else {
                continue;
            };
            match &message.from {
                Author::Operator if to_repo => {
                    issues.entry(issue).or_default().asked = Some((*id, message.is_taken()));
                }
                Author::Session { from, .. } if from.repo == *repo && message.is_question() => {
                    let thread = issues.entry(issue).or_default();
                    thread.waits_for.insert(message.to.clone());
                }
                Author::Operator | Author::Ludwig | Author::Session { .. } => {}
            }
        }
        Threads {
            for_you,
            questions,
            untaken,
            issues,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Ask;
    use crate::{Door, Fact, Sender, Speaker, Value};
    use chrono::{DateTime, TimeZone, Utc};

    fn at(minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 21, 11, minute, 0).unwrap()
    }

    fn repo(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    fn issue(n: &str) -> Option<IssueNumber> {
        Some(n.parse().unwrap())
    }

    fn of(name: &str) -> Speaker {
        let claim = Sender {
            id: format!("session-{name}").parse().unwrap(),
            dir: format!("/projects/{name}"),
            repo: repo(name),
        };
        Door::Shared.admit(claim, &Bus::default()).unwrap()
    }

    fn thread(bus: &Bus, of: &str, n: &str) -> Thread {
        let issues = bus.threads(&repo(of)).issues;
        issues.get(&issue(n).unwrap()).cloned().unwrap_or_default()
    }

    #[test]
    fn an_issue_is_read_where_it_is_written_and_old_lines_have_none() {
        let line = include_str!("../tests/issues.jsonl").trim();
        let fact = Fact::from_line(line).unwrap();
        assert_eq!(fact.to_line().unwrap(), line);
        let Value::Message { issue: two, .. } = fact.value() else {
            panic!("{:?}", fact.value());
        };
        assert_eq!(*two, issue("2"));
        let old = r#"[{"repo":"utsikt"},{"t":"Message","v":{"id":9,"text":"Hi"}},"2026-12-21T11:10:00Z","operator","Assert"]"#;
        let fact = Fact::from_line(old).unwrap();
        assert!(matches!(fact.value(), Value::Message { issue: None, .. }));
        assert_eq!(fact.to_line().unwrap(), old);
    }

    #[test]
    fn what_names_an_issue_is_for_the_operator_until_it_is_closed() {
        let mut bus = Bus::default();
        let a = of("a");
        let question = bus.sent(bus.ask(
            &a,
            Ask {
                issue: issue("13"),
                ..Ask::new(None, "?")
            },
            vec![],
            at(0),
        ));
        bus.sent(bus.say(&a, None, "Building".into(), issue("13"), at(0)));
        bus.sent(bus.ask(&a, Ask::new(None, "Other?"), vec![], at(0)));
        let plan = attachment::Attachment {
            name: "plan.md".into(),
            kind: attachment::FileKind::Text,
            hash: attachment::ContentHash::of(b"plan"),
        };
        bus.sent(bus.show(&a, "Plan".into(), vec![plan], None, at(0)));
        assert_eq!(thread(&bus, "a", "13").for_you, 1, "a status is no item");
        assert_eq!(
            thread(&bus, "b", "13").for_you,
            0,
            "an issue of another repo"
        );
        assert_eq!(bus.threads(&repo("a")).for_you, 3);
        assert_eq!(bus.threads(&repo("a")).questions, 2, "a document is none");
        assert_eq!(
            bus.view(&Utc, &Default::default()).waiting[0].issue,
            issue("13")
        );

        bus.apply(bus.later(question, true, at(1)).unwrap());
        assert_eq!(thread(&bus, "a", "13").for_you, 1, "put off, still open");
        assert_eq!(bus.threads(&repo("a")).for_you, 2);
        assert_eq!(bus.threads(&repo("a")).questions, 1, "put off");
        bus.apply(bus.reply(question, "Yes".into(), at(1)).unwrap());
        assert_eq!(thread(&bus, "a", "13").for_you, 0);
    }

    #[test]
    fn a_repo_waits_for_another_until_its_question_is_answered() {
        let mut bus = Bus::default();
        let to = Some(repo("utsikt"));
        let ask = bus.ask(
            &of("a"),
            Ask {
                issue: issue("8"),
                ..Ask::new(to.clone(), "?")
            },
            vec![],
            at(0),
        );
        let question = bus.sent(ask);
        bus.sent(bus.say(&of("a"), to, "Hi".into(), issue("8"), at(0)));
        let waits = |bus: &Bus| {
            thread(bus, "a", "8")
                .waits_for
                .into_iter()
                .collect::<Vec<_>>()
        };
        assert_eq!(waits(&bus), [repo("utsikt")], "a status waits for nothing");
        assert_eq!(thread(&bus, "utsikt", "8"), Thread::default());
        assert_eq!(
            bus.view(&Utc, &Default::default()).messages[1].issue,
            issue("8")
        );
        let answer = bus.reply_from(&of("utsikt"), question, "80".into(), at(1));
        bus.apply(answer.unwrap());
        assert_eq!(waits(&bus), []);
    }

    #[test]
    fn an_issue_is_asked_of_a_repo_until_it_replies() {
        let mut bus = Bus::default();
        let id = bus.sent(bus.write_to(repo("b"), "work on #2".into(), issue("2"), at(0)));
        bus.sent(bus.write_to(repo("b"), "Hello".into(), None, at(0)));
        let asked = |bus: &Bus| thread(bus, "b", "2").asked;
        assert_eq!(asked(&bus), Some((id, false)));
        assert_eq!(bus.threads(&repo("b")).untaken, 2);
        assert_eq!(thread(&bus, "a", "2"), Thread::default());
        bus.apply(bus.take(&of("b"), id, at(1)).unwrap());
        assert_eq!(asked(&bus), Some((id, true)));
        assert_eq!(bus.threads(&repo("b")).untaken, 1);
        bus.apply(bus.reply_from(&of("b"), id, "On it".into(), at(2)).unwrap());
        assert_eq!(asked(&bus), None);
    }
}
