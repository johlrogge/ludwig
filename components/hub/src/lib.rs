//! The one owner of the [`Bus`], its log and its files. A change is stored first, then
//! folded in, then shown to every subscriber.
//!
//! The hub also shows what the [`Runner`] runs. That is never stored: systemd knows it, and
//! [`Hub::refresh`] looks again.

mod view;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use attachment::{Attachment, File, FileKind, Unfit};
use bus::{Answer, Bus, Fact, Incoming, MessageId, Refusal, RepoName, Sender};
use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use fact_log::{Log, LogError};
use file_store::{FileStore, FileStoreError};
use repos::Repo;
use runner::{Conversation, Run, RunId, Runner, RunnerError, Usage};
use tokio::sync::watch;

pub use view::{Managed, RunView, View};

/// How long a session that was handed a message has to take it. Taking it follows at once
/// after printing it, so this only delays a message whose session died in between.
const HANDOVER: TimeDelta = TimeDelta::seconds(30);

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
    #[error(transparent)]
    Runner(#[from] RunnerError),
}

/// A handle; clones share the same state. Recording writes to disk, and the runner calls
/// other programs, so async code calls those methods on a blocking thread.
#[derive(Clone)]
pub struct Hub(Arc<Shared>);

struct Shared {
    owner: Mutex<Owner>,
    /// Outside the owner's lock: asking systemd takes a while, and nothing else has to
    /// wait for it.
    runner: Runner,
    /// Held while looking at what runs, so that an older look never replaces a newer one.
    looking: Mutex<()>,
}

/// What ran at the last look.
struct Runs {
    /// The runner's repos, in its order.
    managed: Vec<(Repo, Run)>,
    problem: Option<String>,
}

type Show = dyn Fn(&Bus, &Runs) -> View + Send;

struct Owner {
    bus: Bus,
    log: Box<dyn Log>,
    files: Arc<FileStore>,
    now: Box<dyn Fn() -> DateTime<Utc> + Send>,
    show: Box<Show>,
    runs: Runs,
    /// The messages that were handed to a session that hasn't taken them yet, and when.
    /// Not a fact: after a restart a message may be handed out twice, but never lost.
    handed_out: BTreeMap<MessageId, DateTime<Utc>>,
    /// `None` once closed.
    views: Option<watch::Sender<Arc<View>>>,
}

impl Hub {
    /// Pick up where `log` left off; `files` has the files it refers to. `now` is
    /// the clock; the view shows times in `zone`, and what `runner` runs.
    pub fn open<Z>(
        log: impl Log + 'static,
        files: FileStore,
        now: impl Fn() -> DateTime<Utc> + Send + 'static,
        zone: Z,
        runner: Runner,
    ) -> Result<Self, LogError>
    where
        Z: TimeZone + Send + 'static,
        Z::Offset: std::fmt::Display,
    {
        let bus = Bus::replay(log.read()?);
        let stopped = |repo: &Repo| (repo.clone(), Run::Stopped);
        let runs = Runs {
            managed: runner.repos().iter().map(stopped).collect(),
            problem: None,
        };
        let show = move |bus: &Bus, runs: &Runs| View::of(bus, runs, &zone);
        let views = watch::Sender::new(Arc::new(show(&bus, &runs)));
        let hub = Self(Arc::new(Shared {
            owner: Mutex::new(Owner {
                bus,
                log: Box::new(log),
                files: Arc::new(files),
                now: Box::new(now),
                show: Box::new(show),
                runs,
                handed_out: BTreeMap::new(),
                views: Some(views),
            }),
            runner,
            looking: Mutex::new(()),
        }));
        hub.refresh();
        Ok(hub)
    }

    /// Look at what runs, and show it if that is something new. If it can't be told, the
    /// last that was known stays, together with the problem.
    pub fn refresh(&self) {
        let _looking = self.0.looking.lock().expect("a look at what runs panicked");
        let runs = self.0.runner.list();
        let mut owner = self.owner();
        match runs {
            Ok(runs) => {
                for ((_, run), now) in owner.runs.managed.iter_mut().zip(runs) {
                    *run = now;
                }
                owner.runs.problem = None;
            }
            Err(error) => owner.runs.problem = Some(error.to_string()),
        }
        owner.publish();
    }

    /// Start the session of a managed repo.
    pub fn start(&self, repo: &RepoName, conversation: Conversation) -> Result<(), HubError> {
        self.change(|runner| runner.start(repo, conversation))
    }

    /// Begin to end this run of a managed repo, and never a newer one.
    pub fn stop(&self, repo: &RepoName, run: &RunId) -> Result<(), HubError> {
        self.change(|runner| runner.stop(repo, run))
    }

    /// Begin to end what runs for a managed repo now. Returns what that is.
    pub fn stop_current(&self, repo: &RepoName) -> Result<(RunId, Usage), HubError> {
        self.change(|runner| runner.stop_current(repo))
    }

    /// Whether this run still has a process.
    pub fn runs(&self, repo: &RepoName, run: &RunId) -> Result<bool, HubError> {
        Ok(self.0.runner.runs(repo, run)?)
    }

    fn change<T>(
        &self,
        change: impl FnOnce(&Runner) -> Result<T, RunnerError>,
    ) -> Result<T, HubError> {
        let outcome = change(&self.0.runner);
        self.refresh();
        Ok(outcome?)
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

    /// A message from the operator to a repo.
    pub fn write_to(&self, repo: RepoName, text: String) -> Result<MessageId, HubError> {
        self.send(Vec::new(), |bus, _, now| bus.write_to(repo, text, now))
    }

    /// A session is there, though it has nothing to say yet.
    pub fn arrive(&self, sender: &Sender) -> Result<(), HubError> {
        self.settle(|bus, now| Ok(bus.arrive(sender, now)))
    }

    /// Hand out the oldest message to a repo that no session has taken. No other session
    /// gets it for as long as this one has to [take](Self::take) it.
    pub fn next_message(&self, repo: &RepoName) -> Option<Incoming> {
        let mut owner = self.owner();
        let now = (owner.now)();
        // A message from the future was handed out before the clock was set back.
        owner
            .handed_out
            .retain(|_, at| *at <= now && now < *at + HANDOVER);
        let next = owner
            .bus
            .untaken(repo)
            .find(|message| !owner.handed_out.contains_key(&message.id))?;
        owner.handed_out.insert(next.id, now);
        Some(next)
    }

    /// A session has got a message to its repo, so that nobody else needs to.
    pub fn take(&self, sender: &Sender, message: MessageId) -> Result<(), HubError> {
        self.settle(|bus, now| bus.take(sender, message, now))
    }

    /// What a repo took but still has to answer, oldest first.
    pub fn unanswered(&self, repo: &RepoName) -> Vec<Incoming> {
        self.owner().bus.unanswered(repo).collect()
    }

    /// A session's reply to a message to its repo.
    pub fn reply_from(
        &self,
        sender: &Sender,
        item: MessageId,
        text: String,
    ) -> Result<(), HubError> {
        self.settle(|bus, now| bus.reply_from(sender, item, text, now))
    }

    /// The repos that were ever heard from, most recent first.
    pub fn repos(&self) -> Vec<RepoName> {
        self.owner().bus.repos().cloned().collect()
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
        let owner = self.0.owner.lock();
        owner.expect("a change to the bus panicked")
    }
}

impl Owner {
    fn record(&mut self, facts: Vec<Fact>) -> Result<(), LogError> {
        if facts.is_empty() {
            return Ok(());
        }
        self.log.append(&facts)?;
        self.bus.apply(facts);
        self.publish();
        Ok(())
    }

    /// Send the view, unless it looks like the last one.
    fn publish(&self) {
        let Some(views) = &self.views else { return };
        let view = (self.show)(&self.bus, &self.runs);
        views.send_if_modified(|last| {
            let changed = **last != view;
            if changed {
                *last = Arc::new(view);
            }
            changed
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use attachment::ContentHash;
    use fact_log::MemoryLog;
    use file_store::{MemoryStorage, Storage};
    use repos::Bytes;
    use runner::{MemoryUnits, UnitsError, Why};
    use std::io;

    fn now() -> DateTime<Utc> {
        "2026-12-21T11:03:00Z".parse().unwrap()
    }

    fn no_repos() -> Runner {
        Runner::new(Vec::new(), MemoryUnits::new(now))
    }

    fn open(log: impl Log + 'static) -> Hub {
        open_with(log, MemoryStorage::default())
    }

    fn open_with(log: impl Log + 'static, files: impl Storage + 'static) -> Hub {
        Hub::open(log, FileStore::new(files), now, Utc, no_repos()).unwrap()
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

    /// The sessions `a` and `b` of the repo ludwig, and a clock that `tick` moves.
    fn two_sessions(log: impl Log + 'static) -> (Hub, [Sender; 2], impl Fn(TimeDelta)) {
        let clock = Arc::new(Mutex::new(now()));
        let read = clock.clone();
        let hub = Hub::open(
            log,
            FileStore::new(MemoryStorage::default()),
            move || *read.lock().unwrap(),
            Utc,
            no_repos(),
        );
        let sessions = ["a", "b"].map(|id| Sender {
            id: id.parse().unwrap(),
            ..sender()
        });
        let tick = move |by| *clock.lock().unwrap() += by;
        (hub.unwrap(), sessions, tick)
    }

    #[test]
    fn a_message_is_handed_to_one_session() {
        let (hub, [a, b], _) = two_sessions(MemoryLog::default());
        let next = || hub.next_message(&a.repo).map(|m| m.id);
        assert_eq!(next(), None);
        let one = hub.write_to(a.repo.clone(), "One".into()).unwrap();
        let two = hub.write_to(a.repo.clone(), "Two".into()).unwrap();
        assert_eq!([next(), next(), next()], [Some(one), Some(two), None]);
        hub.take(&a, one).unwrap();
        hub.take(&b, two).unwrap();
        assert!(matches!(
            hub.take(&b, one),
            Err(HubError::Refused(Refusal::AlreadyTaken(_)))
        ));
    }

    #[test]
    fn a_message_that_was_handed_out_but_not_taken_comes_back() {
        for by in [HANDOVER, TimeDelta::hours(-1)] {
            let (hub, [a, _], tick) = two_sessions(MemoryLog::default());
            let id = hub.write_to(a.repo.clone(), "One".into()).unwrap();
            let next = || hub.next_message(&a.repo).map(|m| m.id);
            assert_eq!(next(), Some(id));
            tick(HANDOVER / 2);
            assert_eq!(next(), None);
            tick(by);
            assert_eq!(next(), Some(id));

            hub.take(&a, id).unwrap();
            tick(HANDOVER);
            assert_eq!(next(), None);
        }
    }

    #[test]
    fn messages_wait_across_a_restart() {
        let log = MemoryLog::default();
        let (hub, [a, b], _) = two_sessions(log.clone());
        let ask = |text: &str| {
            let to = Some(a.repo.clone());
            hub.ask(&b, to, text.into(), vec![]).unwrap()
        };
        let (taken, handed_out) = (ask("One?"), ask("Two?"));
        hub.next_message(&a.repo).unwrap();
        hub.take(&a, taken).unwrap();
        hub.next_message(&a.repo).unwrap();
        drop(hub);

        let (hub, _, _) = two_sessions(log);
        assert_eq!(hub.unanswered(&a.repo)[0].id, taken);
        assert_eq!(hub.next_message(&a.repo).unwrap().id, handed_out);
        hub.take(&a, handed_out).unwrap();
        hub.reply_from(&a, taken, "Yes".into()).unwrap();
        assert_eq!(
            hub.answer_to(taken),
            Ok(Answer::Answered {
                by: a.repo.clone(),
                reply: "Yes".into()
            })
        );
    }

    #[test]
    fn a_session_that_arrives_makes_its_repo_known() {
        let hub = open(MemoryLog::default());
        assert_eq!(hub.repos(), []);
        hub.arrive(&sender()).unwrap();
        assert_eq!(hub.repos(), [sender().repo]);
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
            assert_eq!(hub.subscribe().unwrap().borrow().bus.waiting, []);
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

    fn name(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    fn repo(of: &str, memory: Bytes) -> Repo {
        let dir = format!("/projects/{of}").into();
        let name = name(of);
        Repo { name, dir, memory }
    }

    /// A hub that manages ludwig and utsikt, and their units.
    fn managing() -> (Hub, MemoryUnits) {
        let units = MemoryUnits::new(now);
        let repos = ["ludwig", "utsikt"].map(|n| repo(n, Bytes::gb(8)));
        let runner = Runner::new(repos.into(), units.clone());
        let files = FileStore::new(MemoryStorage::default());
        let hub = Hub::open(MemoryLog::default(), files, now, Utc, runner);
        (hub.unwrap(), units)
    }

    #[test]
    fn the_log_and_the_runs_become_the_sample_view_of_the_contract() {
        let read = |path: &str| {
            let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
            std::fs::read_to_string(format!("{root}/{path}")).unwrap()
        };
        let sample: serde_json::Value =
            serde_json::from_str(&read("page/web/tests/view.json")).unwrap();
        let mut log = MemoryLog::default();
        for file in ["bus/tests/old.jsonl", "bus/tests/new.jsonl"] {
            let lines = read(file);
            let facts = lines.lines().map(|line| Fact::from_line(line).unwrap());
            log.append(&facts.collect::<Vec<_>>()).unwrap();
        }

        let clock = Arc::new(Mutex::new("2026-12-21T11:01:00Z".parse().unwrap()));
        let units = MemoryUnits::new({
            let clock = clock.clone();
            move || *clock.lock().unwrap()
        });
        let repos = [("ludwig", 8), ("utsikt", 8), ("mdma", 16)];
        let repos = repos.map(|(name, gb)| repo(name, Bytes::gb(gb)));
        let hub = Hub::open(
            log,
            FileStore::new(MemoryStorage::default()),
            now,
            chrono::FixedOffset::east_opt(3600).unwrap(),
            Runner::new(repos.into(), units.clone()),
        )
        .unwrap();
        for name in [name("ludwig"), name("mdma")] {
            hub.start(&name, Conversation::New).unwrap();
        }
        let usage = Usage {
            memory: Bytes(1_290_000_000),
            processes: 14,
        };
        units.uses(&name("ludwig"), usage);
        *clock.lock().unwrap() = "2026-12-21T11:10:00Z".parse().unwrap();
        units.end(&name("mdma"), Some(Why::OutOfMemory));
        hub.refresh();

        let view = hub.subscribe().unwrap().borrow().clone();
        assert_eq!(serde_json::to_value(&*view).unwrap(), sample);
    }

    #[test]
    fn a_look_at_what_runs_is_sent_only_if_something_shown_changed() {
        let (hub, units) = managing();
        let mut views = hub.subscribe().unwrap();
        let mut changed = || {
            let changed = views.has_changed().unwrap();
            views.mark_unchanged();
            changed
        };
        hub.refresh();
        assert!(!changed());
        hub.start(&name("utsikt"), Conversation::New).unwrap();
        assert!(changed(), "a start shows at once");
        let uses = |mb: u64| {
            let memory = Bytes(mb << 20);
            let processes = 5;
            units.uses(&name("utsikt"), Usage { memory, processes });
            hub.refresh();
        };
        uses(321);
        assert!(changed());
        uses(319);
        assert!(!changed(), "it looks the same");
        uses(400);
        assert!(changed());
        let (run, _) = hub.stop_current(&name("utsikt")).unwrap();
        assert!(changed(), "a stop shows at once");
        assert!(!hub.runs(&name("utsikt"), &run).unwrap());
    }

    #[test]
    fn a_problem_is_shown_with_what_was_last_known_until_it_is_over() {
        let (hub, units) = managing();
        hub.start(&name("utsikt"), Conversation::New).unwrap();
        let view = || hub.subscribe().unwrap().borrow().clone();
        let before = view();
        assert_eq!(before.problem, None);
        units.fail(Some(UnitsError("no systemd".into())));
        hub.refresh();
        assert_eq!(view().problem.as_deref(), Some("no systemd"));
        assert_eq!(view().managed, before.managed);
        units.fail(None);
        hub.refresh();
        assert_eq!(view(), before);
    }

    #[test]
    fn what_runs_is_no_fact() {
        let log = MemoryLog::default();
        let runner = Runner::new(vec![repo("utsikt", Bytes::gb(8))], MemoryUnits::new(now));
        let files = FileStore::new(MemoryStorage::default());
        let hub = Hub::open(log.clone(), files, now, Utc, runner).unwrap();
        hub.start(&name("utsikt"), Conversation::New).unwrap();
        hub.stop_current(&name("utsikt")).unwrap();
        assert_eq!(log.read().unwrap(), []);
    }
}
