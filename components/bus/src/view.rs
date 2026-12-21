//! What the page shows. The types mirror `components/page/web/src/api.ts`.

use std::fmt::Display;

use chrono::{DateTime, TimeZone, Utc};
use serde::Serialize;

use crate::{Bus, Kind, MessageId, SessionId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    /// Unanswered, oldest first.
    pub questions: Vec<Question>,
    /// Most recently heard from first.
    pub sessions: Vec<Session>,
    /// Newest first.
    pub history: Vec<HistoryEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Question {
    pub id: MessageId,
    pub session: String,
    pub at: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: SessionId,
    pub name: String,
    pub dir: String,
    pub last_seen: String,
    pub status: Option<String>,
    pub open_questions: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum HistoryEntry {
    Status {
        id: MessageId,
        session: String,
        at: String,
        text: String,
    },
    Answered {
        id: MessageId,
        session: String,
        at: String,
        text: String,
        answer: String,
    },
}

pub(crate) fn derive<Z: TimeZone>(bus: &Bus, zone: &Z) -> View
where
    Z::Offset: Display,
{
    let show = |at: DateTime<Utc>| at.with_timezone(zone).format("%-d %b %H:%M").to_string();
    let name_of = |id: &SessionId| bus.session(id).map_or("", |s| name(&s.dir)).to_owned();

    let questions = bus
        .messages
        .iter()
        .filter(|(_, message)| message.kind == Kind::Question(None))
        .map(|(id, message)| Question {
            id: *id,
            session: name_of(&message.session),
            at: show(message.at),
            text: message.text.clone(),
        })
        .collect();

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
                open_questions: messages()
                    .filter(|m| m.kind == Kind::Question(None))
                    .count(),
            }
        })
        .collect();

    let history = bus
        .history
        .iter()
        .rev()
        .filter_map(|id| {
            let message = &bus.messages[id];
            let (id, session, text) = (*id, name_of(&message.session), message.text.clone());
            match &message.kind {
                Kind::Status => Some(HistoryEntry::Status {
                    id,
                    session,
                    at: show(message.at),
                    text,
                }),
                Kind::Question(answer) => answer.as_ref().map(|answer| HistoryEntry::Answered {
                    id,
                    session,
                    at: show(answer.at),
                    text,
                    answer: answer.text.clone(),
                }),
            }
        })
        .collect();

    View {
        questions,
        sessions,
        history,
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
["session-b",{"t":"Directory","v":"/home/joakim/projects/mdma"},"2026-12-21T11:01:00Z","session","Assert"]
["session-b",{"t":"Question","v":{"id":1,"text":"Which port?"}},"2026-12-21T11:01:00Z","session","Assert"]
["session-b",{"t":"Answer","v":{"question":1,"text":"5839"}},"2026-12-21T11:01:30Z","joakim","Assert"]
["session-a",{"t":"Directory","v":"/home/joakim/projects/ludwig"},"2026-12-21T11:02:00Z","session","Assert"]
["session-a",{"t":"Status","v":{"id":2,"text":"Building the page"}},"2026-12-21T11:02:00Z","session","Assert"]
["session-a",{"t":"Question","v":{"id":3,"text":"Merge the page branch?"}},"2026-12-21T11:03:00Z","session","Assert"]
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
            json!({ "questions": [], "sessions": [], "history": [] })
        );
    }

    #[test]
    fn an_answer_moves_a_question_to_the_top_of_the_history() {
        let mut bus = Bus::replay(facts());
        let id = "3".parse().unwrap();
        let now = "2026-12-21T11:09:00Z".parse().unwrap();
        bus.apply(bus.answer(id, "Yes".into(), now).unwrap());

        let view = bus.view(&cet());
        assert_eq!(view.questions, []);
        assert_eq!(view.sessions[0].open_questions, 0);
        assert_eq!(
            view.sessions[0].last_seen, "21 Dec 12:03",
            "an answer isn't a sign of life"
        );
        assert_eq!(
            view.history[0],
            HistoryEntry::Answered {
                id,
                session: "ludwig".into(),
                at: "21 Dec 12:09".into(),
                text: "Merge the page branch?".into(),
                answer: "Yes".into(),
            }
        );
    }

    #[test]
    fn a_session_is_named_after_its_directory() {
        assert_eq!(name("/projects/ludwig"), "ludwig");
        assert_eq!(name("/projects/ludwig/"), "ludwig");
        assert_eq!(name("/"), "/");
    }
}
