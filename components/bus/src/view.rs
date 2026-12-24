//! What the page shows of the bus. The types mirror `components/page/web/src/api.ts`; the
//! hub adds the rest of its `View`.

use std::collections::BTreeMap;
use std::fmt::Display;

use attachment::{Attachment, FileKind};
use chrono::{DateTime, TimeZone, Utc};
use issue::IssueNumber;
use palette::Color;
use serde::Serialize;

use crate::{Bus, Kind, MessageId, PartNo, Place, RepoName, SessionId, State};

/// The color of each repo on the operator's list. The others have none.
pub type Colors = BTreeMap<RepoName, Color>;

/// `S` is what is told of a session: more than the bus knows, for the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View<S = Session> {
    /// Open items, oldest first.
    pub waiting: Vec<OpenItem>,
    /// Open items that were put off, oldest first.
    pub later: Vec<OpenItem>,
    /// From the bus, the most recently heard from first.
    pub sessions: Vec<S>,
    /// Statuses and closed items, newest first.
    pub history: Vec<HistoryEntry>,
    /// Everything sent to a repo, newest first.
    pub messages: Vec<Message>,
    /// The repos heard from, most recent first.
    pub repos: Vec<RepoName>,
}

impl<S> View<S> {
    /// With what the operator wrote but didn't submit, in each part not answered yet of
    /// the open questions.
    pub fn with_drafts(mut self, draft: impl Fn(MessageId, PartNo) -> Option<String>) -> Self {
        for item in self.waiting.iter_mut().chain(&mut self.later) {
            let id = item.item.id;
            for part in item.parts.iter_mut().filter(|part| part.answer.is_none()) {
                part.draft = draft(id, part.part);
            }
        }
        self
    }

    pub fn with_sessions<T>(self, change: impl FnOnce(Vec<S>) -> Vec<T>) -> View<T> {
        View {
            waiting: self.waiting,
            later: self.later,
            sessions: change(self.sessions),
            history: self.history,
            messages: self.messages,
            repos: self.repos,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Message {
    pub id: MessageId,
    /// `None` for the operator, and for Ludwig.
    pub from: Option<RepoName>,
    /// From Ludwig itself, not from the operator.
    pub ludwig: bool,
    pub to: RepoName,
    pub at: String,
    pub text: String,
    pub files: Vec<FileLink>,
    pub taken: bool,
    pub open: bool,
    /// Whether `from` is proven, and not only what the sender says.
    pub proven: bool,
    pub reply: Option<MessageReply>,
    /// An issue of the sending repo; for the operator's message, of the receiving one.
    pub issue: Option<IssueNumber>,
    /// The sending repo's; `None` for the operator and for a repo that isn't listed.
    pub color: Option<Color>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MessageReply {
    /// `None` for the operator.
    pub from: Option<RepoName>,
    pub at: String,
    pub text: String,
    /// Whether `from` is proven, and not only what the sender says.
    pub proven: bool,
}

/// What the operator still has to deal with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OpenItem {
    #[serde(flatten)]
    pub item: Item,
    /// Whether the item's `session` is proven, and not only what the sender says.
    pub proven: bool,
    /// An issue of the repo it is from.
    pub issue: Option<IssueNumber>,
    /// Whether it is a question in parts, which the page answers in one form.
    #[serde(rename = "inParts")]
    pub in_parts: bool,
    /// What a question asks, part by part; nothing for a document.
    pub parts: Vec<PartView>,
}

/// One part of a question: the question itself if it has no parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartView {
    pub part: PartNo,
    /// What the part asks; `None` for the question itself.
    pub text: Option<String>,
    /// The answers it offers, as the session wrote them.
    pub options: Vec<String>,
    pub answer: Option<String>,
    pub answered_at: Option<String>,
    /// What the operator wrote but didn't submit; the hub fills it in.
    pub draft: Option<String>,
    /// If the operator amended `answer`, which is then its latest text.
    pub amended: Option<Amended>,
    /// Whether the operator can amend `answer`: it has one, and the repo that asked is
    /// known.
    pub amendable: bool,
}

/// How an answer was amended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Amended {
    /// When it was last amended.
    pub at: String,
    /// The texts it had before, the latest first.
    pub was: Vec<Earlier>,
    /// The operator's message that told the repo of the latest amendment.
    pub notice: MessageId,
}

/// A text that an answer had before it was amended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Earlier {
    pub text: String,
    /// When it was given, or amended to it.
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    pub kind: MessageKind,
    pub id: MessageId,
    pub session: String,
    pub at: String,
    pub text: String,
    pub files: Vec<FileLink>,
    /// Its repo's; `None` for a repo that isn't listed or isn't known.
    pub color: Option<Color>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageKind {
    Status,
    Question,
    Document,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileLink {
    pub name: String,
    pub url: String,
    pub kind: LinkKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkKind {
    Text,
    Picture,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: SessionId,
    pub name: String,
    pub dir: String,
    pub last_seen: String,
    pub status: Option<String>,
    pub waiting: usize,
    /// Its repo's; `None` for a repo that isn't listed or isn't known.
    pub color: Option<Color>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryEntry {
    #[serde(flatten)]
    pub item: Item,
    /// A document's reply, or the answer to a question in one part.
    pub reply: Option<String>,
    /// Whether it is a question in parts, whose answers are in `parts`.
    #[serde(rename = "inParts")]
    pub in_parts: bool,
    /// What a question asked and what was answered; nothing for anything else.
    pub parts: Vec<PartView>,
}

/// A time as the page shows it.
pub fn show_time<Z: TimeZone>(at: DateTime<Utc>, zone: &Z) -> String
where
    Z::Offset: Display,
{
    at.with_timezone(zone).format("%-d %b %H:%M").to_string()
}

pub(crate) fn derive<Z: TimeZone>(bus: &Bus, zone: &Z, colors: &Colors) -> View
where
    Z::Offset: Display,
{
    let show = |at| show_time(at, zone);
    let color_of = |repo: Option<&RepoName>| repo.and_then(|repo| colors.get(repo)).copied();
    let item = |id: MessageId, message: &crate::Message, at| {
        let session = bus.session(&message.session);
        let repo = message.repo.as_ref();
        // What an old log didn't say is the repo that its session later said it is in.
        let place = session.map(|session| &session.place);
        let repo = repo.or_else(|| place.and_then(|place| place.repo.as_ref()));
        Item {
            kind: match message.kind {
                Kind::Status => MessageKind::Status,
                Kind::Question { .. } => MessageKind::Question,
                Kind::Document { .. } => MessageKind::Document,
            },
            id,
            session: message
                .repo
                .as_ref()
                .map_or_else(|| place.map_or_else(String::new, name), RepoName::to_string),
            at: show(at),
            text: message.text.clone(),
            files: links(id, message.kind.files()),
            color: color_of(repo),
        }
    };
    let parts = |message: &crate::Message| -> Vec<PartView> {
        let Some(asked) = message.kind.asked() else {
            return Vec::new();
        };
        let parts = asked.parts().each().map(|(part, text, options)| {
            let given = asked.given(part);
            PartView {
                part,
                text: text.map(str::to_owned),
                options: options.as_slice().to_vec(),
                answer: given.map(|given| given.text.clone()),
                answered_at: given.map(|given| show(given.at)),
                draft: None,
                amended: given.and_then(|given| {
                    let amended = given.amended?;
                    let was = given.was.iter().rev().map(|earlier| Earlier {
                        text: earlier.text.clone(),
                        at: show(earlier.at),
                    });
                    Some(Amended {
                        at: show(amended.at),
                        was: was.collect(),
                        notice: amended.notice,
                    })
                }),
                amendable: bus.amendable(message, given),
            }
        });
        parts.collect()
    };
    let open = |put_off| {
        bus.messages
            .iter()
            .filter(|(_, message)| is_open(message, put_off))
            .map(|(id, message)| OpenItem {
                item: item(*id, message, message.at),
                proven: message.proven,
                issue: message.issue,
                in_parts: message.kind.in_parts(),
                parts: parts(message),
            })
            .collect()
    };

    let sessions = bus
        .sessions
        .iter()
        .rev()
        .map(|session| {
            let messages = || {
                bus.messages
                    .values()
                    .rev()
                    .filter(|m| m.session == session.id)
            };
            Session {
                id: session.id.clone(),
                name: name(&session.place),
                dir: session.place.dir.clone(),
                last_seen: show(session.last_seen),
                status: messages()
                    .find(|m| m.kind == Kind::Status)
                    .map(|m| m.text.clone()),
                waiting: messages().filter(|m| is_open(m, false)).count(),
                color: color_of(session.place.repo.as_ref()),
            }
        })
        .collect();

    let history = bus
        .history
        .iter()
        .rev()
        .map(|id| {
            let message = &bus.messages[id];
            let at = match message.kind.state() {
                Some(State::Closed { at, .. }) => at,
                Some(State::Open { .. }) | None => message.at,
            };
            HistoryEntry {
                item: item(*id, message, at),
                reply: message.kind.reply().map(str::to_owned),
                in_parts: message.kind.in_parts(),
                parts: parts(message),
            }
        })
        .collect();

    let messages = bus
        .repo_messages
        .iter()
        .rev()
        .map(|(id, message)| Message {
            id: *id,
            from: message.sender().cloned(),
            ludwig: message.from == crate::repo_messages::Author::Ludwig,
            to: message.to.clone(),
            at: show(message.at),
            text: message.text.clone(),
            files: links(*id, &message.files),
            taken: message.is_taken(),
            open: message.is_open(),
            proven: message.is_proven(),
            reply: message.reply.as_ref().map(|reply| MessageReply {
                from: reply.from.as_ref().map(|from| from.repo.clone()),
                at: show(reply.at),
                text: reply.text.clone(),
                proven: reply.is_proven(),
            }),
            issue: message.issue,
            color: color_of(message.sender()),
        })
        .collect();

    View {
        waiting: open(false),
        later: open(true),
        sessions,
        history,
        messages,
        repos: bus.repos().cloned().collect(),
    }
}

fn is_open(message: &crate::Message, put_off: bool) -> bool {
    message.kind.state() == Some(State::Open { later: put_off })
}

fn links(item: MessageId, files: &[Attachment]) -> Vec<FileLink> {
    let links = (0..).zip(files).map(|(n, file)| link(item, n, file));
    links.collect()
}

fn link(item: MessageId, n: usize, file: &Attachment) -> FileLink {
    FileLink {
        name: file.name.clone(),
        url: format!("/files/{item}/{n}"),
        kind: match file.kind {
            FileKind::Text => LinkKind::Text,
            FileKind::Png | FileKind::Jpeg | FileKind::Gif | FileKind::Webp => LinkKind::Picture,
        },
    }
}

fn name(place: &Place) -> String {
    session_name(place.repo.as_ref(), &place.dir)
}

/// A session is named after its repo, or its directory if the repo isn't known.
pub fn session_name(repo: Option<&RepoName>, dir: &str) -> String {
    let repo = repo.map(ToString::to_string);
    repo.unwrap_or_else(|| last_part(dir).to_owned())
}

/// The last part of a directory; `/` has none and is its own name.
fn last_part(dir: &str) -> &str {
    dir.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Fact;
    use chrono::FixedOffset;
    use serde_json::json;

    /// Every kind of fact as it was written before repos could be written to. Logs with
    /// these lines exist: never change them.
    const OLD_LOG: &str = include_str!("../tests/old.jsonl");

    /// What came after, in the same format as the log file. The hub's tests turn both into
    /// the sample view of the contract.
    const NEW_LOG: &str = include_str!("../tests/new.jsonl");

    /// What sessions that Ludwig started do, through their repos' own doors.
    const STARTED_LOG: &str = include_str!("../tests/started.jsonl");

    /// What names an issue. The hub's tests add it to the sample.
    const ISSUES_LOG: &str = include_str!("../tests/issues.jsonl");

    /// Questions in several parts, answered part by part. The hub's tests add it to the
    /// sample.
    const PARTS_LOG: &str = include_str!("../tests/parts.jsonl");

    /// An answer to a part, amended, and the message that told its repo. The hub's tests
    /// add it to the sample.
    const AMENDED_LOG: &str = include_str!("../tests/amended.jsonl");

    fn parse(log: &str) -> impl Iterator<Item = Fact> {
        log.trim()
            .lines()
            .map(|line| Fact::from_line(line).unwrap())
    }

    fn facts() -> impl Iterator<Item = Fact> {
        parse(OLD_LOG)
    }

    fn believed(claim: crate::Sender) -> crate::Speaker {
        let door = crate::Door::Shared;
        door.admit(claim, &Bus::default()).unwrap()
    }

    fn cet() -> FixedOffset {
        FixedOffset::east_opt(3600).unwrap()
    }

    #[test]
    fn an_old_log_gives_the_view_it_always_gave_with_each_question_in_one_part() {
        let view = Bus::replay(facts()).view(&cet(), &Colors::new());
        assert_eq!(
            serde_json::to_value(view).unwrap(),
            json!({
                "waiting": [
                    {
                        "kind": "question",
                        "color": null,
                        "id": 3,
                        "session": "ludwig",
                        "proven": false,
                        "issue": null,
                        "inParts": false,
                        "parts": [
                            {
                                "part": 1,
                                "text": null,
                                "options": [],
                                "answer": null,
                                "answeredAt": null,
                                "draft": null,
                                "amended": null,
                                "amendable": false
                            }
                        ],
                        "at": "21 Dec 12:03",
                        "text": "Is this the right vision?",
                        "files": [
                            {
                                "name": "VISION.md",
                                "url": "/files/3/0",
                                "kind": "text"
                            }
                        ]
                    },
                    {
                        "kind": "document",
                        "color": null,
                        "id": 5,
                        "session": "ludwig",
                        "proven": false,
                        "issue": null,
                        "inParts": false,
                        "parts": [],
                        "at": "21 Dec 12:05",
                        "text": "",
                        "files": [
                            {
                                "name": "shots/dark.png",
                                "url": "/files/5/0",
                                "kind": "picture"
                            }
                        ]
                    }
                ],
                "later": [
                    {
                        "kind": "question",
                        "color": null,
                        "id": 4,
                        "session": "mdma",
                        "proven": false,
                        "issue": null,
                        "inParts": false,
                        "parts": [
                            {
                                "part": 1,
                                "text": null,
                                "options": [],
                                "answer": null,
                                "answeredAt": null,
                                "draft": null,
                                "amended": null,
                                "amendable": false
                            }
                        ],
                        "at": "21 Dec 12:04",
                        "text": "Which port?",
                        "files": []
                    }
                ],
                "sessions": [
                    {
                        "id": "session-b",
                        "name": "mdma",
                        "dir": "/home/nannette/projects/mdma",
                        "lastSeen": "21 Dec 12:06",
                        "status": null,
                        "waiting": 0,
                        "color": null
                    },
                    {
                        "id": "session-a",
                        "name": "ludwig",
                        "dir": "/home/nannette/projects/ludwig",
                        "lastSeen": "21 Dec 12:05",
                        "status": "Building the page",
                        "waiting": 2,
                        "color": null
                    }
                ],
                "history": [
                    {
                        "kind": "document",
                        "color": null,
                        "id": 6,
                        "session": "mdma",
                        "at": "21 Dec 12:07",
                        "text": "The release notes",
                        "files": [
                            {
                                "name": "NOTES.md",
                                "url": "/files/6/0",
                                "kind": "text"
                            }
                        ],
                        "reply": null,
                        "inParts": false,
                        "parts": []
                    },
                    {
                        "kind": "question",
                        "color": null,
                        "id": 1,
                        "session": "ludwig",
                        "at": "21 Dec 12:06",
                        "text": "Merge the page branch?",
                        "files": [],
                        "reply": "Yes",
                        "inParts": false,
                        "parts": [
                            {
                                "part": 1,
                                "text": null,
                                "options": [],
                                "answer": "Yes",
                                "answeredAt": "21 Dec 12:06",
                                "draft": null,
                                "amended": null,
                                "amendable": false
                            }
                        ]
                    },
                    {
                        "kind": "status",
                        "color": null,
                        "id": 2,
                        "session": "ludwig",
                        "at": "21 Dec 12:02",
                        "text": "Building the page",
                        "files": [],
                        "reply": null,
                        "inParts": false,
                        "parts": []
                    }
                ],
                "messages": [],
                "repos": []
            })
        );
    }

    #[test]
    fn facts_are_written_the_way_they_are_read() {
        let lines: Vec<String> = facts()
            .chain(parse(NEW_LOG))
            .chain(parse(STARTED_LOG))
            .chain(parse(ISSUES_LOG))
            .chain(parse(PARTS_LOG))
            .chain(parse(AMENDED_LOG))
            .map(|fact| fact.to_line().unwrap())
            .collect();
        assert_eq!(
            lines.join("\n"),
            [
                OLD_LOG,
                NEW_LOG,
                STARTED_LOG,
                ISSUES_LOG,
                PARTS_LOG,
                AMENDED_LOG
            ]
            .map(str::trim)
            .join("\n")
        );
    }

    #[test]
    fn an_empty_log_is_an_empty_view() {
        assert_eq!(
            serde_json::to_value(Bus::default().view(&Utc, &Colors::new())).unwrap(),
            json!({
                "waiting": [], "later": [], "sessions": [], "history": [],
                "messages": [], "repos": []
            })
        );
    }

    #[test]
    fn a_reply_moves_an_item_to_the_top_of_the_history() {
        let mut bus = Bus::replay(facts());
        let id = "4".parse().unwrap();
        let now = "2026-12-21T11:09:00Z".parse().unwrap();
        bus.apply(bus.reply(id, "5839".into(), now).unwrap());

        let view = bus.view(&cet(), &Colors::new());
        assert_eq!(view.later, []);
        assert_eq!(
            view.sessions[0].last_seen, "21 Dec 12:06",
            "a reply isn't a sign of life"
        );
        let newest = &view.history[0];
        assert_eq!(
            (newest.item.id, newest.item.at.as_str()),
            (id, "21 Dec 12:09")
        );
        assert_eq!(newest.reply.as_deref(), Some("5839"));
        assert_eq!(newest.parts[0].answer.as_deref(), Some("5839"));
    }

    #[test]
    fn an_item_that_is_taken_back_waits_in_its_old_place() {
        let mut bus = Bus::replay(facts());
        let now = "2026-12-21T11:09:00Z".parse().unwrap();
        bus.apply(bus.later("4".parse().unwrap(), false, now).unwrap());

        let view = bus.view(&cet(), &Colors::new());
        assert_eq!(view.later, []);
        let waiting: Vec<String> = view.waiting.iter().map(|i| i.item.id.to_string()).collect();
        assert_eq!(waiting, ["3", "4", "5"]);
        assert_eq!(view.sessions[0].waiting, 1);
    }

    #[test]
    fn a_directory_from_an_old_log_is_no_repo_until_a_session_says_so() {
        let mut bus = Bus::replay(facts());
        let sender = believed(crate::Sender {
            id: "session-a".parse().unwrap(),
            dir: "/home/nannette/projects/ludwig".into(),
            repo: "ludwig".parse().unwrap(),
        });
        let now = "2026-12-21T11:09:00Z".parse().unwrap();
        bus.apply(bus.arrive(&sender, now));
        assert_eq!(
            bus.view(&Utc, &Colors::new()).repos,
            [sender.repo().clone()]
        );
    }

    #[test]
    fn a_session_is_named_after_its_directory_until_its_repo_is_known() {
        for (dir, name) in [
            ("/projects/ludwig", "ludwig"),
            ("/projects/ludwig/", "ludwig"),
            ("/", "/"),
        ] {
            let line = format!(
                r#"["a",{{"t":"Directory","v":"{dir}"}},"2026-12-21T11:01:00Z","session","Assert"]"#
            );
            let mut bus = Bus::replay(parse(&line));
            assert_eq!(bus.view(&Utc, &Colors::new()).sessions[0].name, name);

            let sender = believed(crate::Sender {
                id: "a".parse().unwrap(),
                dir: dir.into(),
                repo: "utsikt".parse().unwrap(),
            });
            let now = "2026-12-21T11:09:00Z".parse().unwrap();
            bus.apply(bus.arrive(&sender, now));
            let session = &bus.view(&Utc, &Colors::new()).sessions[0];
            assert_eq!(
                (session.name.as_str(), session.dir.as_str()),
                ("utsikt", dir)
            );
        }
    }

    #[test]
    fn the_answers_a_question_offers_go_through_the_log_to_the_view() {
        let speaker = believed(crate::Sender {
            id: "a".parse().unwrap(),
            dir: "/projects/a".into(),
            repo: "a".parse().unwrap(),
        });
        let options = vec!["Yes".to_owned(), "<b>No</b>".to_owned()];
        let ask = crate::Ask {
            parts: crate::Parts::new(options.clone(), vec![]).unwrap(),
            ..crate::Ask::new(None, "Merge?")
        };
        let now = "2026-12-21T11:09:00Z".parse().unwrap();
        let (_, facts) = Bus::default().ask(&speaker, ask, vec![], now).unwrap();
        let lines: Vec<String> = facts.iter().map(|f| f.to_line().unwrap()).collect();
        let question = lines.last().unwrap();
        assert!(
            question.contains(r#""options":["Yes","<b>No</b>"]"#),
            "{question}"
        );
        let read = lines.iter().map(|line| Fact::from_line(line).unwrap());
        let view = Bus::replay(read).view(&Utc, &Colors::new());
        assert_eq!(view.waiting[0].parts[0].options, options);

        let ask = crate::Ask::new(None, "?");
        let (_, facts) = Bus::default().ask(&speaker, ask, vec![], now).unwrap();
        let line = facts.last().unwrap().to_line().unwrap();
        assert!(!line.contains("options"), "{line}");
    }

    #[test]
    fn a_question_in_parts_shows_each_part_and_moves_to_the_history_with_its_last() {
        let bus = Bus::replay(facts().chain(parse(PARTS_LOG)));
        let view = bus.view(&cet(), &Colors::new());
        let open = view.waiting.iter().find(|i| i.item.id.to_string() == "11");
        assert_eq!(
            serde_json::to_value(&open.unwrap().parts).unwrap(),
            json!([
                {
                    "part": 1,
                    "text": "Who is it for?",
                    "options": [],
                    "answer": "Joakim, on his phone too",
                    "answeredAt": "21 Dec 12:10",
                    "draft": null,
                    "amended": null,
                    "amendable": false
                },
                {
                    "part": 2,
                    "text": "Which port?",
                    "options": ["5839", "8080"],
                    "answer": null,
                    "answeredAt": null,
                    "draft": null,
                    "amended": null,
                    "amendable": false
                }
            ])
        );
        let newest = &view.history[0];
        assert_eq!(
            (newest.item.id.to_string(), newest.item.at.as_str()),
            ("12".to_owned(), "21 Dec 12:12")
        );
        let answers: Vec<_> = newest.parts.iter().map(|p| p.answer.as_deref()).collect();
        assert_eq!(
            answers,
            [Some("0.2.0"), Some("None")],
            "the last answer closes it"
        );
        assert_eq!(newest.reply, None);
    }

    #[test]
    fn an_amended_answer_shows_its_latest_text_and_the_earlier_in_its_old_place() {
        let logs = [OLD_LOG, NEW_LOG, PARTS_LOG, AMENDED_LOG];
        let bus = Bus::replay(logs.into_iter().flat_map(parse));
        let view = bus.view(&cet(), &Colors::new());
        let newest = &view.history[0];
        assert_eq!(
            (newest.item.id.to_string(), newest.item.at.as_str()),
            ("12".to_owned(), "21 Dec 12:12")
        );
        assert_eq!(
            serde_json::to_value(&newest.parts[0]).unwrap(),
            json!({
                "part": 1,
                "text": "Which version?",
                "options": [],
                "answer": "0.3.0",
                "answeredAt": "21 Dec 12:12",
                "draft": null,
                "amended": {
                    "at": "21 Dec 12:12",
                    "was": [{ "text": "0.2.0", "at": "21 Dec 12:12" }],
                    "notice": 13
                },
                "amendable": true
            })
        );
        assert_eq!(newest.parts[1].amended, None);
        let waiting = view.waiting.iter().find(|i| i.item.id.to_string() == "11");
        let amendable: Vec<_> = waiting.unwrap().parts.iter().map(|p| p.amendable).collect();
        assert_eq!(amendable, [true, false], "only the part with an answer");
        let notice = &view.messages[0];
        assert_eq!(
            (notice.id.to_string(), notice.from.as_ref()),
            ("13".into(), None)
        );
        assert_eq!(notice.to.to_string(), "ludwig");
        assert!(notice.text.starts_with("Amended answer to 12 part 1"));
    }

    #[test]
    fn a_question_in_one_part_is_written_as_before_and_in_parts_with_its_parts() {
        let speaker = believed(crate::Sender {
            id: "a".parse().unwrap(),
            dir: "/projects/a".into(),
            repo: "a".parse().unwrap(),
        });
        let now = "2026-12-21T11:09:00Z".parse().unwrap();
        let parts = vec![
            ("Who?".to_owned(), vec![]),
            ("Port?".to_owned(), vec!["5839".to_owned()]),
        ];
        let ask = crate::Ask {
            parts: crate::Parts::new(vec![], parts).unwrap(),
            ..crate::Ask::new(None, "Vision")
        };
        let mut bus = Bus::default();
        let (id, facts) = bus.ask(&speaker, ask, vec![], now).unwrap();
        let line = facts.last().unwrap().to_line().unwrap();
        assert!(
            line.contains(r#""parts":[{"text":"Who?"},{"text":"Port?","options":["5839"]}]"#),
            "{line}"
        );
        assert!(!line.contains(r#""options":[]"#), "{line}");
        bus.apply(facts);
        let filled = crate::Filled::new(vec![(crate::PartNo::FIRST, "Me".into())]).unwrap();
        let line = bus.answer(id, filled, now).unwrap()[0].to_line().unwrap();
        assert!(
            line.contains(r#"{"t":"Answered","v":{"item":1,"answers":[{"part":1,"text":"Me"}]}}"#),
            "{line}"
        );

        let (id, facts) = bus
            .ask(&speaker, crate::Ask::new(None, "?"), vec![], now)
            .unwrap();
        bus.apply(facts);
        let filled = crate::Filled::one("Yes".into()).unwrap();
        let line = bus.answer(id, filled, now).unwrap()[0].to_line().unwrap();
        assert!(
            line.contains(r#"{"t":"Reply","v":{"item":2,"text":"Yes"}}"#),
            "{line}"
        );
    }

    #[test]
    fn what_comes_from_a_listed_repo_has_its_color_and_the_rest_none() {
        let bus = Bus::replay(facts().chain(parse(NEW_LOG)));
        let colors = Colors::from([("ludwig".parse().unwrap(), Color::Teal)]);
        let view = bus.view(&Utc, &colors);
        let teal = |name: &str| (name == "ludwig").then_some(Color::Teal);
        let items = view.waiting.iter().chain(&view.later).map(|i| &i.item);
        let items = items.chain(view.history.iter().map(|entry| &entry.item));
        let items: Vec<_> = items.map(|i| (i.session.as_str(), i.color)).collect();
        assert!(items.contains(&("ludwig", Some(Color::Teal))), "{items:?}");
        assert!(items.contains(&("mdma", None)), "{items:?}");
        for (session, color) in items {
            assert_eq!(color, teal(session), "{session}");
        }
        for session in &view.sessions {
            assert_eq!(session.color, teal(&session.name), "{}", session.name);
        }
        assert!(!view.messages.is_empty());
        for message in &view.messages {
            let from = message.from.as_ref().map(ToString::to_string);
            assert_eq!(
                message.color,
                teal(from.as_deref().unwrap_or("")),
                "{from:?}"
            );
        }
    }

    #[test]
    fn only_a_line_from_a_repos_own_door_proves_anything() {
        let view = Bus::replay(facts().chain(parse(NEW_LOG))).view(&Utc, &Colors::new());
        assert!(view.waiting.iter().all(|item| !item.proven));
        let claimed = view.messages.iter().filter(|m| m.from.is_some());
        assert!(claimed.clone().count() > 0 && claimed.clone().all(|m| !m.proven));

        let bus = Bus::replay(facts().chain(parse(NEW_LOG)).chain(parse(STARTED_LOG)));
        let view = bus.view(&Utc, &Colors::new());
        let last = view.waiting.last().unwrap();
        assert_eq!((&*last.item.session, last.proven), ("utsikt", true));
        let reply = view.messages[0].reply.as_ref().unwrap();
        assert_eq!(reply.from, Some("utsikt".parse().unwrap()));
        assert!(reply.proven);
    }
}
