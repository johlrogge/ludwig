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

fn open(log: MemoryLog, drafts: impl Store + 'static) -> Hub {
    let watch = Watch::new(::sessions::MemorySessions::default(), |_| Ok(None));
    Hub::open(
        log,
        FileStore::new(MemoryStorage::default()),
        now,
        Utc,
        Runner::new(Vec::new(), MemoryUnits::new(now)),
        watch,
        crate::Files::memory(MemoryFiles::default()),
        Stores {
            drafts: Box::new(drafts),
            ..Stores::in_memory()
        },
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
fn asked(log: MemoryLog, store: impl Store + 'static) -> Hub {
    let hub = open(log, store);
    if hub.owner().bus.may_draft("1".parse().unwrap(), []).is_err() {
        let parts = ["Who?", "Port?", "Name?"].map(|t| (t.to_owned(), vec![]));
        let ask = Ask {
            parts: bus::Parts::new(vec![], parts.into()).unwrap(),
            ..Ask::new(None, "Vision")
        };
        hub.ask(&speaker(), ask, vec![], None).unwrap();
        let shown = File {
            name: "NOTES.md".into(),
            contents: b"notes".to_vec(),
        };
        hub.show(&speaker(), String::new(), vec![shown], None, None)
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
    let (log, store) = (MemoryLog::default(), MemoryStore::named("drafts"));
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
    let hub = asked(MemoryLog::default(), MemoryStore::named("drafts"));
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
    let store = MemoryStore::named("drafts");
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
    let next = hub.ask(&speaker(), ask, vec![], None).unwrap();
    hub.save_drafts(next, vec![(part(2), "B".into())]).unwrap();
    let kept = String::from_utf8(store.read().unwrap().unwrap()).unwrap();
    assert_eq!(kept, format!(r#"{{"{next}":{{"2":"B"}}}}"#));
}

/// Keeps nothing: the disk is full.
struct Full;

impl Store for Full {
    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        Ok(Some(b"{\"1\":{\"2\":\"kept\"}}".to_vec()))
    }

    fn write(&self, _: &[u8]) -> io::Result<()> {
        Err(io::ErrorKind::StorageFull.into())
    }

    fn set_aside(&self, _: DateTime<Utc>) -> io::Result<SetAside> {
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

fn problem(hub: &Hub) -> Option<String> {
    hub.subscribe().unwrap().borrow().problem.clone()
}

#[test]
fn drafts_that_cannot_be_read_are_set_aside_and_ludwig_starts_without_them() {
    let store = MemoryStore::named("drafts");
    store.write(b"[1, 2]").unwrap();
    let hub = asked(MemoryLog::default(), store.clone());
    assert_eq!(drafts_shown(&hub), [None, None, None]);
    let aside = store.set_aside_so_far();
    let name = "drafts.unreadable-20261221T110300Z";
    assert_eq!(aside, [(name.to_owned(), b"[1, 2]".to_vec())]);
    let problem = problem(&hub).unwrap();
    assert!(problem.starts_with(&format!("the drafts could not be read, so Ludwig started without them; they are kept as {name}: ")), "{problem}");
    hub.save_drafts("1".parse().unwrap(), vec![(part(1), "Me".into())])
        .unwrap();
    assert_eq!(drafts_shown(&hub), [Some("Me".into()), None, None]);
}

/// Can't be read, nor moved.
struct Unreadable;

impl Store for Unreadable {
    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        Err(io::ErrorKind::PermissionDenied.into())
    }

    fn write(&self, _: &[u8]) -> io::Result<()> {
        panic!("drafts that could not be set aside are never replaced");
    }

    fn set_aside(&self, _: DateTime<Utc>) -> io::Result<SetAside> {
        Err(io::ErrorKind::PermissionDenied.into())
    }
}

#[test]
fn drafts_that_can_neither_be_read_nor_set_aside_are_never_replaced() {
    let hub = asked(MemoryLog::default(), Unreadable);
    let problem = problem(&hub).unwrap();
    assert!(
        problem.ends_with("so Ludwig keeps no drafts: move drafts.json out of Ludwig's data directory and restart Ludwig"),
        "{problem}"
    );
    let refused = hub.save_drafts("1".parse().unwrap(), vec![(part(1), "Me".into())]);
    assert!(
        matches!(refused, Err(HubError::Drafts(DraftsError::Stuck(_)))),
        "{refused:?}"
    );
}

/// Notes, at each write, whether the hub's lock was free.
#[derive(Clone, Default)]
struct Watching {
    hub: Arc<Mutex<Option<Hub>>>,
    free: Arc<Mutex<Vec<bool>>>,
}

impl Store for Watching {
    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        Ok(None)
    }

    fn write(&self, _: &[u8]) -> io::Result<()> {
        let hub = self.hub.lock().unwrap();
        let free = hub.as_ref().unwrap().0.owner.try_lock().is_ok();
        self.free.lock().unwrap().push(free);
        Ok(())
    }

    fn set_aside(&self, _: DateTime<Utc>) -> io::Result<SetAside> {
        unreachable!()
    }
}

#[test]
fn drafts_are_written_outside_the_hubs_lock() {
    let store = Watching::default();
    let hub = asked(MemoryLog::default(), store.clone());
    *store.hub.lock().unwrap() = Some(hub.clone());
    hub.save_drafts("1".parse().unwrap(), vec![(part(1), "Me".into())])
        .unwrap();
    assert_eq!(*store.free.lock().unwrap(), [true]);
    store.hub.lock().unwrap().take();
}

#[test]
fn a_save_changes_only_the_parts_it_gives() {
    let hub = asked(MemoryLog::default(), MemoryStore::named("drafts"));
    let item = "1".parse().unwrap();
    hub.save_drafts(item, vec![(part(1), "From the phone".into())])
        .unwrap();
    hub.save_drafts(item, vec![(part(2), "From here".into())])
        .unwrap();
    let both = [
        Some("From the phone".into()),
        Some("From here".into()),
        None,
    ];
    assert_eq!(drafts_shown(&hub), both);
    hub.save_drafts(item, vec![(part(1), "".into())]).unwrap();
    assert_eq!(drafts_shown(&hub), [None, Some("From here".into()), None]);
}

#[test]
fn drafts_and_answers_are_bounded() {
    let hub = asked(MemoryLog::default(), MemoryStore::named("drafts"));
    let item: MessageId = "1".parse().unwrap();
    let long = "é".repeat(bus::LONGEST_ANSWER + 1);
    let refused = hub.save_drafts(item, vec![(part(2), long.clone())]);
    let too_long = "the draft of part 2 is longer than 1000 characters";
    assert!(matches!(refused, Err(HubError::Refused(r)) if r.to_string() == too_long));
    let filled = Filled::new(vec![(part(2), long)]).unwrap();
    let refused = hub.answer(item, filled).unwrap_err().to_string();
    assert_eq!(
        refused,
        "the answer to part 2 is longer than 1000 characters"
    );

    let longest = "a".repeat(bus::LONGEST_ANSWER);
    let parts: Vec<_> = (1..=8).map(|n| (format!("{n}?"), vec![])).collect();
    let refused = (0..40).find_map(|_| {
        let ask = Ask {
            parts: bus::Parts::new(vec![], parts.clone()).unwrap(),
            ..Ask::new(None, "More")
        };
        let id = hub.ask(&speaker(), ask, vec![], None).unwrap();
        let all = (1..=8).map(|n| (part(n), longest.clone())).collect();
        hub.save_drafts(id, all).err()
    });
    let refused = refused.expect("40 questions of 8 long drafts are too much");
    assert!(matches!(refused, HubError::Drafts(DraftsError::TooLarge)));
    assert_eq!(
        refused.to_string(),
        "the drafts would take more than 256 KiB: submit or clear some first"
    );
}

/// Moves the drafts, but can't sync the directory.
struct Unsynced(MemoryStore);

impl Store for Unsynced {
    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        self.0.read()
    }

    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        self.0.write(bytes)
    }

    fn set_aside(&self, at: DateTime<Utc>) -> io::Result<SetAside> {
        let moved = self.0.set_aside(at)?;
        Ok(SetAside {
            unsynced: Some(io::ErrorKind::StorageFull.into()),
            ..moved
        })
    }
}

#[test]
fn drafts_that_were_moved_but_not_synced_are_set_aside_all_the_same() {
    let store = MemoryStore::named("drafts");
    store.write(b"nonsense").unwrap();
    let hub = asked(MemoryLog::default(), Unsynced(store.clone()));
    let problem = problem(&hub).unwrap();
    assert!(problem.contains("started without them"), "{problem}");
    assert!(
        problem.contains("the move may not outlive a crash"),
        "{problem}"
    );
    hub.save_drafts("1".parse().unwrap(), vec![(part(1), "Me".into())])
        .unwrap();
    assert_eq!(drafts_shown(&hub), [Some("Me".into()), None, None]);
}

#[test]
fn a_save_that_makes_the_drafts_smaller_is_never_refused() {
    let store = MemoryStore::named("drafts");
    let huge = "a".repeat(140_000);
    let kept = format!(r#"{{"1":{{"1":"{huge}","2":"{huge}","3":"{huge}"}}}}"#);
    store.write(kept.as_bytes()).unwrap();
    let hub = asked(MemoryLog::default(), store);
    let item = "1".parse().unwrap();
    hub.save_drafts(item, vec![(part(1), "short".into())])
        .unwrap();
    hub.save_drafts(item, vec![(part(1), "".into())]).unwrap();
    let refused = hub.save_drafts(item, vec![(part(1), "a".repeat(1000))]);
    assert!(matches!(
        refused,
        Err(HubError::Drafts(DraftsError::TooLarge))
    ));
}
