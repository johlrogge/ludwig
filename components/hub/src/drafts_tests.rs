//! The operator's drafts, in memory: what is kept, what the view shows, what is refused.

use super::*;
use fact_log::MemoryLog;
use file_store::MemoryStorage;
use issue::MemoryFiles;
use runner::MemoryUnits;
use std::io;

fn now() -> DateTime<Utc> {
    "2026-12-21T11:03:00Z".parse().unwrap()
}

fn open(log: MemoryLog) -> Hub {
    let watch = Watch::new(::sessions::MemorySessions::default(), |_| Ok(None));
    Hub::open(
        log,
        FileStore::new(MemoryStorage::default()),
        now,
        Utc,
        Runner::new(Vec::new(), MemoryUnits::new(now)),
        watch,
        MemoryFiles::default(),
        goals::MemoryFiles::default(),
        vec![],
    )
    .unwrap()
}

fn speaker() -> Speaker {
    let sender = Sender {
        id: "session-a".parse().unwrap(),
        dir: "/projects/ludwig".into(),
        repo: "ludwig".parse().unwrap(),
    };
    Door::Shared.admit(sender, &Bus::default()).unwrap()
}

fn part(n: u32) -> PartNo {
    n.to_string().parse().unwrap()
}

/// A hub with a question in three parts, number 1, and a document, number 2.
fn asked(log: MemoryLog, store: impl DraftStore + 'static) -> Hub {
    let hub = open(log).with_drafts(store).unwrap();
    if hub.owner().bus.may_draft("1".parse().unwrap(), []).is_err() {
        let parts = ["Who?", "Port?", "Name?"].map(|t| (t.to_owned(), vec![]));
        let ask = Ask {
            parts: bus::Parts::new(vec![], parts.into()).unwrap(),
            ..Ask::new(None, "Vision")
        };
        hub.ask(&speaker(), ask, vec![]).unwrap();
        let shown = File {
            name: "NOTES.md".into(),
            contents: b"notes".to_vec(),
        };
        hub.show(&speaker(), String::new(), vec![shown], None)
            .unwrap();
    }
    hub
}

fn drafts_shown(hub: &Hub) -> Vec<Option<String>> {
    let view = hub.subscribe().unwrap().borrow().clone();
    let question = view
        .bus
        .waiting
        .iter()
        .find(|i| i.item.id.to_string() == "1");
    let parts = &question.unwrap().parts;
    parts.iter().map(|part| part.draft.clone()).collect()
}

#[test]
fn a_draft_is_shown_and_outlives_the_hub_until_its_part_is_answered() {
    let (log, store) = (MemoryLog::default(), MemoryDrafts::default());
    let hub = asked(log.clone(), store.clone());
    let item = "1".parse().unwrap();
    let parts = vec![(part(1), "Me".into()), (part(3), "Lud".into())];
    hub.save_drafts(item, parts).unwrap();
    let saved = vec![Some("Me".into()), None, Some("Lud".into())];
    assert_eq!(drafts_shown(&hub), saved);
    drop(hub);

    let hub = asked(log.clone(), store.clone());
    assert_eq!(drafts_shown(&hub), saved, "after a restart");
    let blank = vec![(part(1), "Me".into()), (part(3), " ".into())];
    hub.save_drafts(item, blank).unwrap();
    assert_eq!(drafts_shown(&hub), [Some("Me".into()), None, None]);
    let filled = Filled::new(vec![(part(1), "Joakim".into())]).unwrap();
    hub.answer(item, filled).unwrap();
    assert_eq!(
        drafts_shown(&hub),
        [None, None, None],
        "an answer is no draft"
    );
    let refused = hub.save_drafts(item, vec![(part(1), "x".into())]);
    let answered = Refusal::PartAnswered {
        item,
        part: part(1),
    };
    assert!(matches!(refused, Err(HubError::Refused(r)) if r == answered));
    hub.save_drafts(item, vec![]).unwrap();
    assert_eq!(store.read().unwrap().as_deref(), Some(&b"{}"[..]));
}

#[test]
fn only_open_parts_of_an_open_question_have_drafts() {
    let hub = asked(MemoryLog::default(), MemoryDrafts::default());
    let refused = |item: &str, n: u32| match hub
        .save_drafts(item.parse().unwrap(), vec![(part(n), "x".into())])
    {
        Err(HubError::Refused(refusal)) => refusal.to_string(),
        other => panic!("{other:?}"),
    };
    assert_eq!(refused("1", 4), "1 has no part 4");
    assert_eq!(
        refused("2", 1),
        "2 is not a question, so it takes no answer"
    );
    assert_eq!(refused("9", 1), "there is no question or document 9");
}

#[test]
fn the_drafts_of_a_closed_question_go_at_the_next_save() {
    let store = MemoryDrafts::default();
    let hub = asked(MemoryLog::default(), store.clone());
    let one: MessageId = "1".parse().unwrap();
    hub.save_drafts(one, vec![(part(1), "Me".into())]).unwrap();
    let all = (1..=3).map(|n| (part(n), "x".to_owned())).collect();
    hub.answer(one, Filled::new(all).unwrap()).unwrap();
    let parts = vec![("A?".to_owned(), vec![]), ("B?".to_owned(), vec![])];
    let ask = Ask {
        parts: bus::Parts::new(vec![], parts).unwrap(),
        ..Ask::new(None, "Next")
    };
    let next = hub.ask(&speaker(), ask, vec![]).unwrap();
    hub.save_drafts(next, vec![(part(2), "B".into())]).unwrap();
    let kept = String::from_utf8(store.read().unwrap().unwrap()).unwrap();
    assert_eq!(kept, format!(r#"{{"{next}":{{"2":"B"}}}}"#));
}

/// Keeps nothing: the disk is full.
struct Full;

impl DraftStore for Full {
    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        Ok(Some(b"{\"1\":{\"2\":\"kept\"}}".to_vec()))
    }

    fn write(&self, _: &[u8]) -> io::Result<()> {
        Err(io::ErrorKind::StorageFull.into())
    }
}

#[test]
fn a_draft_that_could_not_be_kept_is_an_error_and_changes_nothing() {
    let hub = asked(MemoryLog::default(), Full);
    assert_eq!(drafts_shown(&hub), [None, Some("kept".into()), None]);
    let failed = hub.save_drafts("1".parse().unwrap(), vec![(part(1), "Me".into())]);
    assert!(matches!(
        failed,
        Err(HubError::Drafts(DraftsError::Write(_)))
    ));
    assert_eq!(drafts_shown(&hub), [None, Some("kept".into()), None]);
}

#[test]
fn drafts_that_are_not_what_ludwig_writes_are_refused() {
    let store = MemoryDrafts::default();
    store.write(b"[1, 2]").unwrap();
    let refused = open(MemoryLog::default()).with_drafts(store).err();
    assert!(
        matches!(refused, Some(DraftsError::Unreadable(_))),
        "{refused:?}"
    );
}
