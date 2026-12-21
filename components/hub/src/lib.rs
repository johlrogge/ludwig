//! The one owner of the [`Bus`], its log and its files. A change is stored first, then
//! folded in, then shown to every subscriber.

use std::sync::{Arc, Mutex, MutexGuard};

use attachment::{Attachment, File, FileKind, Unfit};
use bus::view::View;
use bus::{Answer, Bus, Fact, MessageId, Refusal, RepoName, Sender};
use chrono::{DateTime, TimeZone, Utc};
use fact_log::{Log, LogError};
use file_store::{FileStore, FileStoreError};
use tokio::sync::watch;

#[derive(Debug, thiserror::Error)]
pub enum HubError {
    #[error(transparent)]
    Refused(#[from] Refusal),
    #[error(transparent)]
    Unfit(#[from] Unfit),
    #[error(transparent)]
    Log(#[from] LogError),
    #[error(transparent)]
    Files(#[from] FileStoreError),
}

/// A handle; clones share the same state. Recording writes to disk, so async code
/// calls those methods on a blocking thread.
#[derive(Clone)]
pub struct Hub(Arc<Mutex<Owner>>);

struct Owner {
    bus: Bus,
    log: Box<dyn Log>,
    files: Arc<FileStore>,
    now: Box<dyn Fn() -> DateTime<Utc> + Send>,
    show: Box<dyn Fn(&Bus) -> View + Send>,
    /// `None` once closed.
    views: Option<watch::Sender<Arc<View>>>,
}

impl Hub {
    /// Pick up where `log` left off; `files` has the files it refers to. `now` is
    /// the clock; the view shows times in `zone`.
    pub fn open<Z>(
        log: impl Log + 'static,
        files: FileStore,
        now: impl Fn() -> DateTime<Utc> + Send + 'static,
        zone: Z,
    ) -> Result<Self, LogError>
    where
        Z: TimeZone + Send + 'static,
        Z::Offset: std::fmt::Display,
    {
        let bus = Bus::replay(log.read()?);
        let views = watch::Sender::new(Arc::new(bus.view(&zone)));
        Ok(Self(Arc::new(Mutex::new(Owner {
            bus,
            log: Box::new(log),
            files: Arc::new(files),
            now: Box::new(now),
            show: Box::new(move |bus| bus.view(&zone)),
            views: Some(views),
        }))))
    }

    pub fn say(
        &self,
        sender: &Sender,
        to: Option<RepoName>,
        text: String,
    ) -> Result<MessageId, HubError> {
        self.send(Vec::new(), |bus, _, now| bus.say(sender, to, text, now))
    }

    pub fn ask(
        &self,
        sender: &Sender,
        to: Option<RepoName>,
        text: String,
        files: Vec<File>,
    ) -> Result<MessageId, HubError> {
        self.send(files, |bus, files, now| {
            bus.ask(sender, to, text, files, now)
        })
    }

    pub fn show(
        &self,
        sender: &Sender,
        text: String,
        files: Vec<File>,
    ) -> Result<MessageId, HubError> {
        self.send(files, |bus, files, now| bus.show(sender, text, files, now))
    }

    /// The files are stored before the fact that refers to them. If that fact can't be
    /// stored, they stay behind, unused and harmless.
    fn send(
        &self,
        files: Vec<File>,
        decide: impl FnOnce(
            &Bus,
            Vec<Attachment>,
            DateTime<Utc>,
        ) -> Result<(MessageId, Vec<Fact>), Refusal>,
    ) -> Result<MessageId, HubError> {
        let attachments = attachment::attach(&files)?;
        let mut owner = self.owner();
        let (id, facts) = decide(&owner.bus, attachments.clone(), (owner.now)())?;
        for (attachment, file) in attachments.iter().zip(&files) {
            owner.files.put(&attachment.hash, &file.contents)?;
        }
        owner.record(facts)?;
        Ok(id)
    }

    /// The operator's reply, which closes the item.
    pub fn reply(&self, item: MessageId, text: String) -> Result<(), HubError> {
        self.settle(|bus, now| bus.reply(item, text, now))
    }

    /// The operator read a document, which closes it.
    pub fn read(&self, document: MessageId) -> Result<(), HubError> {
        self.settle(|bus, now| bus.read(document, now))
    }

    /// The operator puts an open item off, or takes it back.
    pub fn later(&self, item: MessageId, later: bool) -> Result<(), HubError> {
        self.settle(|bus, now| bus.later(item, later, now))
    }

    fn settle(
        &self,
        decide: impl FnOnce(&Bus, DateTime<Utc>) -> Result<Vec<Fact>, Refusal>,
    ) -> Result<(), HubError> {
        let mut owner = self.owner();
        let facts = decide(&owner.bus, (owner.now)())?;
        Ok(owner.record(facts)?)
    }

    pub fn answer_to(&self, item: MessageId) -> Result<Answer, Refusal> {
        self.owner().bus.answer_to(item)
    }

    /// The contents of an item's file, as they were when it was sent.
    pub fn file(&self, item: MessageId, n: usize) -> Result<(FileKind, Vec<u8>), HubError> {
        let (file, files) = {
            let owner = self.owner();
            (owner.bus.file(item, n)?.clone(), owner.files.clone())
        };
        Ok((file.kind, files.get(&file.hash)?))
    }

    /// The current view and every later one. `None` once the hub is closed.
    pub fn subscribe(&self) -> Option<watch::Receiver<Arc<View>>> {
        self.owner().views.as_ref().map(watch::Sender::subscribe)
    }

    /// End every subscription, so that nothing waits for a next view.
    pub fn close(&self) {
        self.owner().views = None;
    }

    fn owner(&self) -> MutexGuard<'_, Owner> {
        self.0.lock().expect("a change to the bus panicked")
    }
}

impl Owner {
    fn record(&mut self, facts: Vec<Fact>) -> Result<(), LogError> {
        if facts.is_empty() {
            return Ok(());
        }
        self.log.append(&facts)?;
        self.bus.apply(facts);
        if let Some(views) = &self.views {
            views.send_replace(Arc::new((self.show)(&self.bus)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use attachment::ContentHash;
    use fact_log::MemoryLog;
    use file_store::{MemoryStorage, Storage};
    use std::io;

    fn now() -> DateTime<Utc> {
        "2026-12-21T11:03:00Z".parse().unwrap()
    }

    fn open(log: impl Log + 'static) -> Hub {
        open_with(log, MemoryStorage::default())
    }

    fn open_with(log: impl Log + 'static, files: impl Storage + 'static) -> Hub {
        Hub::open(log, FileStore::new(files), now, Utc).unwrap()
    }

    fn file(contents: &str) -> File {
        File {
            name: "VISION.md".into(),
            contents: contents.into(),
        }
    }

    fn sender() -> Sender {
        Sender {
            id: "session-a".parse().unwrap(),
            dir: "/projects/ludwig".into(),
            repo: "ludwig".parse().unwrap(),
        }
    }

    /// Reads like an empty log, but is full.
    struct FullLog;

    impl Log for FullLog {
        fn read(&self) -> Result<Vec<Fact>, LogError> {
            Ok(Vec::new())
        }

        fn append(&mut self, _: &[Fact]) -> Result<(), LogError> {
            Err(LogError::Broken)
        }
    }

    /// Has no room for a file.
    struct FullStorage;

    impl Storage for FullStorage {
        fn write(&self, _: &ContentHash, _: &[u8]) -> io::Result<()> {
            Err(io::ErrorKind::StorageFull.into())
        }

        fn read(&self, _: &ContentHash) -> io::Result<Vec<u8>> {
            Err(io::ErrorKind::NotFound.into())
        }
    }

    #[test]
    fn everything_survives_a_restart() {
        let (log, files) = (MemoryLog::default(), MemoryStorage::default());
        let hub = open_with(log.clone(), files.clone());
        let ask = |text: &str| hub.ask(&sender(), None, text.into(), vec![]).unwrap();
        let (answered, put_off) = (ask("Which port?"), ask("Merge?"));
        hub.reply(answered, "5839".into()).unwrap();
        hub.later(put_off, true).unwrap();
        let sent = vec![file("one"), file("two")];
        let document = hub.show(&sender(), String::new(), sent).unwrap();
        hub.read(document).unwrap();
        let before = hub.subscribe().unwrap().borrow().clone();
        drop(hub);

        let hub = open_with(log, files);
        assert_eq!(*hub.subscribe().unwrap().borrow(), before);
        assert_eq!(
            hub.answer_to(answered),
            Ok(Answer::Closed {
                reply: Some("5839".into())
            })
        );
        assert_eq!(hub.answer_to(put_off), Ok(Answer::Open { later: true }));
        assert_eq!(hub.answer_to(document), Ok(Answer::Closed { reply: None }));
        assert_eq!(
            hub.file(document, 1).unwrap(),
            (FileKind::Text, b"two".to_vec())
        );
        let next = hub.say(&sender(), None, "Back".into()).unwrap();
        assert!(next > document, "ids continue: {next}");
    }

    #[test]
    fn every_change_reaches_a_subscriber() {
        let hub = open(MemoryLog::default());
        let mut views = hub.subscribe().unwrap();
        let mut changed = || {
            let changed = views.has_changed().unwrap();
            views.mark_unchanged();
            changed
        };
        assert!(!changed());
        hub.say(&sender(), None, "Building".into()).unwrap();
        assert!(changed());
        let question = hub.ask(&sender(), None, "Merge?".into(), vec![]).unwrap();
        assert!(changed());
        hub.later(question, true).unwrap();
        assert!(changed());
        hub.later(question, true).unwrap();
        assert!(!changed(), "it was put off already");
        hub.reply(question, "Yes".into()).unwrap();
        assert!(changed());
        assert!(hub.reply(question, "No".into()).is_err());
        assert!(!changed(), "a refusal changes nothing");
    }

    #[test]
    fn a_failed_write_is_an_error_and_changes_nothing() {
        let log = MemoryLog::default();
        let no_room_for_facts = open(FullLog);
        let no_room_for_files = open_with(log.clone(), FullStorage);
        let ask = |hub: &Hub| hub.ask(&sender(), None, "Merge?".into(), vec![file("one")]);
        assert!(matches!(
            ask(&no_room_for_facts),
            Err(HubError::Log(LogError::Broken))
        ));
        assert!(matches!(
            ask(&no_room_for_files),
            Err(HubError::Files(FileStoreError::Write(_)))
        ));
        assert_eq!(log.read().unwrap(), [], "no fact without its file");
        for hub in [no_room_for_facts, no_room_for_files] {
            assert_eq!(hub.subscribe().unwrap().borrow().waiting, []);
            assert!(hub.answer_to("1".parse().unwrap()).is_err());
        }
    }

    #[test]
    fn a_refused_message_stores_no_files() {
        let files = MemoryStorage::default();
        let hub = open_with(MemoryLog::default(), files.clone());
        let refused = hub.ask(&sender(), None, " ".into(), vec![file("one")]);
        assert!(matches!(
            refused,
            Err(HubError::Refused(Refusal::EmptyText))
        ));
        assert!(files.read(&ContentHash::of(b"one")).is_err());

        let binary = File {
            name: "tool".into(),
            contents: vec![0xff],
        };
        let refused = hub.show(&sender(), String::new(), vec![file("one"), binary]);
        assert!(matches!(
            refused,
            Err(HubError::Unfit(Unfit::UnknownKind(name))) if name == "tool"
        ));
        assert!(files.read(&ContentHash::of(b"one")).is_err());
    }

    #[test]
    fn closing_ends_the_subscriptions() {
        let hub = open(MemoryLog::default());
        let views = hub.subscribe().unwrap();
        hub.close();
        assert!(views.has_changed().is_err());
        assert!(hub.subscribe().is_none());
    }
}
