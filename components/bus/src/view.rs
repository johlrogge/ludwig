//! What the page shows. The types mirror `components/page/web/src/api.ts`.

use std::fmt::Display;

use attachment::{Attachment, FileKind};
use chrono::{DateTime, TimeZone, Utc};
use serde::Serialize;

use crate::{Bus, Kind, Message, MessageId, SessionId, State};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    /// Open items, oldest first.
    pub waiting: Vec<Item>,
    /// Open items that were put off, oldest first.
    pub later: Vec<Item>,
    /// Most recently heard from first.
    pub sessions: Vec<Session>,
    /// Statuses and closed items, newest first.
    pub history: Vec<HistoryEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    pub kind: MessageKind,
    pub id: MessageId,
    pub session: String,
    pub at: String,
    pub text: String,
    pub files: Vec<FileLink>,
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryEntry {
    #[serde(flatten)]
    pub item: Item,
    pub reply: Option<String>,
}

pub(crate) fn derive<Z: TimeZone>(bus: &Bus, zone: &Z) -> View
where
    Z::Offset: Display,
{
    let show = |at: DateTime<Utc>| at.with_timezone(zone).format("%-d %b %H:%M").to_string();
    let item = |id: MessageId, message: &Message, at| Item {
        kind: match message.kind {
            Kind::Status => MessageKind::Status,
            Kind::Question { .. } => MessageKind::Question,
            Kind::Document { .. } => MessageKind::Document,
        },
        id,
        session: bus
            .session(&message.session)
            .map_or("", |s| name(&s.dir))
            .to_owned(),
        at: show(at),
        text: message.text.clone(),
        files: (0..)
            .zip(message.kind.files())
            .map(|(n, file)| link(id, n, file))
            .collect(),
    };
    let open = |put_off| {
        bus.messages
            .iter()
            .filter(|(_, message)| is_open(message, put_off))
            .map(|(id, message)| item(*id, message, message.at))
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
                name: name(&session.dir).to_owned(),
                dir: session.dir.clone(),
                last_seen: show(session.last_seen),
                status: messages()
                    .find(|m| m.kind == Kind::Status)
                    .map(|m| m.text.clone()),
                waiting: messages().filter(|m| is_open(m, false)).count(),
            }
        })
        .collect();

    let history = bus
        .history
        .iter()
        .rev()
        .map(|id| {
            let message = &bus.messages[id];
            let (at, reply) = match message.kind.state() {
                Some(State::Closed { at, reply }) => (at, reply),
                Some(State::Open { .. }) | None => (message.at, None),
            };
            HistoryEntry {
                item: item(*id, message, at),
                reply: reply.map(str::to_owned),
            }
        })
        .collect();

    View {
        waiting: open(false),
        later: open(true),
        sessions,
        history,
    }
}

fn is_open(message: &Message, put_off: bool) -> bool {
    message.kind.state() == Some(State::Open { later: put_off })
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

/// The last part of a directory; `/` has none and is its own name.
fn name(dir: &str) -> &str {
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

    /// The lines as they are in the log file, so this pins the storage format too.
    const LOG: &str = r#"
["session-a",{"t":"Directory","v":"/home/nannette/projects/ludwig"},"2026-12-21T11:01:00Z","session","Assert"]
["session-a",{"t":"Question","v":{"id":1,"text":"Merge the page branch?","files":[]}},"2026-12-21T11:01:00Z","session","Assert"]
["session-a",{"t":"Status","v":{"id":2,"text":"Building the page"}},"2026-12-21T11:02:00Z","session","Assert"]
["session-a",{"t":"Question","v":{"id":3,"text":"Is this the right vision?","files":[{"name":"VISION.md","kind":"text","hash":"b18602a5751734a715f91ec2df5207f8101490b226b0a5f09f994b1c7f654657"}]}},"2026-12-21T11:03:00Z","session","Assert"]
["session-b",{"t":"Directory","v":"/home/nannette/projects/mdma"},"2026-12-21T11:04:00Z","session","Assert"]
["session-b",{"t":"Question","v":{"id":4,"text":"Which port?","files":[]}},"2026-12-21T11:04:00Z","session","Assert"]
["session-a",{"t":"Document","v":{"id":5,"text":"","files":[{"name":"shots/dark.png","kind":"png","hash":"dae8c65d5385ecbac37896e90cb726436121305c83c08861c250a07853e297d1"}]}},"2026-12-21T11:05:00Z","session","Assert"]
["session-b",{"t":"Document","v":{"id":6,"text":"The release notes","files":[{"name":"NOTES.md","kind":"text","hash":"99745d225ce143b02ff42aa535dd47e4e0bdf87c7a4aec1578415704e3a329c4"}]}},"2026-12-21T11:06:00Z","session","Assert"]
["session-a",{"t":"Reply","v":{"item":1,"text":"Yes"}},"2026-12-21T11:06:00Z","operator","Assert"]
["session-b",{"t":"Later","v":{"item":4,"later":true}},"2026-12-21T11:06:00Z","operator","Assert"]
["session-b",{"t":"Read","v":{"document":6}},"2026-12-21T11:07:00Z","operator","Assert"]
"#;

    fn facts() -> impl Iterator<Item = Fact> {
        LOG.trim()
            .lines()
            .map(|line| Fact::from_line(line).unwrap())
    }

    fn cet() -> FixedOffset {
        FixedOffset::east_opt(3600).unwrap()
    }

    #[test]
    fn the_log_becomes_the_sample_view_of_the_contract() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../page/web/tests/view.json");
        let sample: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let view = Bus::replay(facts()).view(&cet());
        assert_eq!(serde_json::to_value(view).unwrap(), sample);
    }

    #[test]
    fn facts_are_written_the_way_they_are_read() {
        let lines: Vec<String> = facts().map(|fact| fact.to_line().unwrap()).collect();
        assert_eq!(lines.join("\n"), LOG.trim());
    }

    #[test]
    fn an_empty_log_is_an_empty_view() {
        assert_eq!(
            serde_json::to_value(Bus::default().view(&Utc)).unwrap(),
            json!({ "waiting": [], "later": [], "sessions": [], "history": [] })
        );
    }

    #[test]
    fn a_reply_moves_an_item_to_the_top_of_the_history() {
        let mut bus = Bus::replay(facts());
        let id = "4".parse().unwrap();
        let now = "2026-12-21T11:09:00Z".parse().unwrap();
        bus.apply(bus.reply(id, "5839".into(), now).unwrap());

        let view = bus.view(&cet());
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
    }

    #[test]
    fn an_item_that_is_taken_back_waits_in_its_old_place() {
        let mut bus = Bus::replay(facts());
        let now = "2026-12-21T11:09:00Z".parse().unwrap();
        bus.apply(bus.later("4".parse().unwrap(), false, now).unwrap());

        let view = bus.view(&cet());
        assert_eq!(view.later, []);
        let waiting: Vec<String> = view.waiting.iter().map(|i| i.id.to_string()).collect();
        assert_eq!(waiting, ["3", "4", "5"]);
        assert_eq!(view.sessions[0].waiting, 1);
    }

    #[test]
    fn a_session_is_named_after_its_directory() {
        assert_eq!(name("/projects/ludwig"), "ludwig");
        assert_eq!(name("/projects/ludwig/"), "ludwig");
        assert_eq!(name("/"), "/");
    }
}
