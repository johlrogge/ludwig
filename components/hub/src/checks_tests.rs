//! Whether the sessions that Ludwig started still hear it: in memory, with a clock that the
//! tests move.

use super::*;
use ::sessions::MemorySessions;
use fact_log::{LogError, MemoryLog};
use file_store::MemoryStorage;
use issue::MemoryFiles;
use repos::{Bytes, Repo};
use runner::MemoryUnits;
use std::sync::atomic::{AtomicBool, Ordering};

fn name(name: &str) -> RepoName {
    name.parse().unwrap()
}

/// Stores facts unless the test says that it is full.
#[derive(Clone)]
struct FillingLog {
    log: MemoryLog,
    full: Arc<AtomicBool>,
}

impl Log for FillingLog {
    fn read(&self) -> Result<Vec<Fact>, LogError> {
        self.log.read()
    }

    fn append(&mut self, facts: &[Fact]) -> Result<(), LogError> {
        if self.full.load(Ordering::SeqCst) {
            return Err(LogError::Broken);
        }
        self.log.append(facts)
    }
}

/// A hub that manages utsikt, whose session Ludwig started at 14:00, and mdma, whose
/// session it didn't start.
struct Checked {
    hub: Hub,
    log: MemoryLog,
    /// Whether the log refuses what is appended.
    full: Arc<AtomicBool>,
    units: MemoryUnits,
    clock: Arc<Mutex<DateTime<Utc>>>,
    sequence: Mutex<u64>,
}

impl Checked {
    fn new() -> Self {
        let clock = Arc::new(Mutex::new("2026-12-22T14:00:00Z".parse().unwrap()));
        let read = clock.clone();
        let units = MemoryUnits::new(move || *read.lock().unwrap());
        let log = MemoryLog::default();
        let full = Arc::new(AtomicBool::new(false));
        let hub = Self::open(&log, &full, &units, &clock);
        hub.start(&name("utsikt"), Conversation::New).unwrap();
        Self {
            hub,
            log,
            full,
            units,
            clock,
            sequence: Mutex::new(0),
        }
    }

    /// A daemon on the log and the units, as one that starts again has them.
    fn open(
        log: &MemoryLog,
        full: &Arc<AtomicBool>,
        units: &MemoryUnits,
        clock: &Arc<Mutex<DateTime<Utc>>>,
    ) -> Hub {
        let read = clock.clone();
        let now = move || *read.lock().unwrap();
        let repo = |repo: &str| Repo {
            name: name(repo),
            dir: format!("/projects/{repo}").into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color: None,
            commands: Default::default(),
        };
        let watch = Watch::new(MemorySessions::default(), |_| Ok(None));
        let log = FillingLog {
            log: log.clone(),
            full: full.clone(),
        };
        Hub::open(
            log,
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(vec![repo("utsikt"), repo("mdma")], units.clone()),
            watch,
            crate::Files::memory(MemoryFiles::default()),
            crate::Stores::in_memory(),
            vec![],
        )
        .unwrap()
        .with_pause(|_| {})
    }

    /// The daemon starts again: all that it kept in memory is gone.
    fn reopened(self) -> Self {
        let hub = Self::open(&self.log, &self.full, &self.units, &self.clock);
        hub.refresh();
        Self { hub, ..self }
    }

    fn minutes(&self, minutes: i64) {
        *self.clock.lock().unwrap() += TimeDelta::minutes(minutes);
    }

    /// utsikt's session, through its own door.
    fn session(&self) -> Speaker {
        let claim = Sender {
            id: "a".parse().unwrap(),
            dir: "/projects/utsikt".into(),
            repo: name("utsikt"),
        };
        self.hub.admit(&Door::Of(name("utsikt")), claim).unwrap()
    }

    fn told(&self, reported: Reported) {
        let mut sequence = self.sequence.lock().unwrap();
        *sequence += 1;
        let session = self.session();
        self.hub.told(&session, reported, *sequence, None).unwrap();
    }

    /// A look at what runs, then the checks.
    fn check(&self) {
        self.hub.refresh();
        self.hub.check_sessions().unwrap();
    }

    fn view(&self) -> Arc<View> {
        self.hub.subscribe().unwrap().borrow().clone()
    }

    /// The messages from Ludwig itself to a repo, oldest first.
    fn ludwig_wrote(&self, to: &str) -> Vec<(MessageId, String)> {
        let view = self.view();
        let messages = view.bus.messages.iter().rev();
        let messages = messages.filter(|m| m.ludwig && m.to == name(to) && m.from.is_none());
        messages.map(|m| (m.id, m.text.clone())).collect()
    }

    /// Ludwig's checks of utsikt: not its follow-ups.
    fn pings(&self) -> Vec<MessageId> {
        let wrote = self.ludwig_wrote("utsikt").into_iter();
        let pings = wrote.filter(|(_, text)| text.starts_with("Ludwig checks that you hear it"));
        pings.map(|(id, _)| id).collect()
    }

    fn told_coordinator(&self) -> Vec<String> {
        let told = self.ludwig_wrote("ludwig").into_iter();
        told.map(|(_, text)| text).collect()
    }

    fn not_responding(&self) -> Option<NotResponding> {
        let view = self.view();
        let deck = view.decks.iter().find(|deck| deck.repo == name("utsikt"));
        deck.unwrap().not_responding.clone()
    }

    fn starts(&self) -> Vec<Conversation> {
        let started = self.units.started().into_iter();
        started.map(|(_, conversation)| conversation).collect()
    }
}

/// utsikt works from 14:00 and is pinged at 14:30, with no hook since.
fn pinged() -> (Checked, MessageId) {
    let utsikt = Checked::new();
    utsikt.told(Reported::Started);
    utsikt.told(Reported::Doing(Doing::Working));
    utsikt.minutes(29);
    utsikt.check();
    assert_eq!(utsikt.pings(), [], "29 minutes without a hook");
    utsikt.minutes(1);
    utsikt.check();
    let pings = utsikt.pings();
    let [ping] = pings[..] else {
        panic!("{pings:?}");
    };
    (utsikt, ping)
}

#[test]
fn a_session_that_works_with_no_hook_for_half_an_hour_is_pinged_once() {
    let (utsikt, ping) = pinged();
    let text = format!(
        "Ludwig checks that you hear it. First make your issues true: what you work on is \
             doing, what waits names its needs, and if you can't go on, run `ludwig blocked`, with \
             `--on` what you wait on. Then reply with one word, what your repo does: `ludwig reply \
             {ping} working`, `ludwig reply {ping} blocked` or `ludwig reply {ping} idle`."
    );
    assert_eq!(utsikt.ludwig_wrote("utsikt"), [(ping, text)]);
    let incoming: Vec<_> = utsikt
        .hub
        .next_message(&utsikt.session())
        .into_iter()
        .collect();
    assert_eq!(incoming[0].wants, bus::Wants::Reply);
    assert!(incoming[0].ludwig && incoming[0].from.is_none());
    utsikt.minutes(5);
    utsikt.check();
    assert_eq!(utsikt.pings(), [ping], "once");
    assert_eq!(utsikt.not_responding(), None);
}

#[test]
fn a_hook_or_idle_is_no_reason_to_ping() {
    let utsikt = Checked::new();
    utsikt.told(Reported::Doing(Doing::Working));
    utsikt.minutes(20);
    utsikt.told(Reported::Doing(Doing::Working));
    utsikt.minutes(20);
    utsikt.check();
    assert_eq!(utsikt.pings(), [], "a hook 20 minutes ago");
    utsikt.told(Reported::Doing(Doing::Idle));
    utsikt.minutes(60);
    utsikt.check();
    assert_eq!(utsikt.pings(), [], "idle, with nothing untaken");
}

#[test]
fn a_message_untaken_for_15_minutes_brings_a_ping() {
    let utsikt = Checked::new();
    utsikt.told(Reported::Doing(Doing::Idle));
    utsikt.hub.write_to(name("utsikt"), "Hello".into()).unwrap();
    utsikt.minutes(14);
    utsikt.check();
    assert_eq!(utsikt.pings(), []);
    utsikt.minutes(1);
    utsikt.check();
    assert_eq!(utsikt.pings().len(), 1);
}

#[test]
fn a_ping_that_is_taken_brings_no_restart() {
    let (utsikt, ping) = pinged();
    utsikt.minutes(9);
    utsikt.hub.take(&utsikt.session(), ping).unwrap();
    utsikt.minutes(5);
    utsikt.check();
    assert_eq!(utsikt.not_responding(), None);
    assert_eq!(utsikt.told_coordinator(), Vec::<String>::new());
    assert_eq!(utsikt.starts(), [Conversation::New]);
    // It takes Ludwig's follow-up as well, which would bring a check of its own untaken.
    let (follow_up, _) = utsikt.follow_up();
    utsikt.hub.take(&utsikt.session(), follow_up).unwrap();
    utsikt.minutes(15);
    utsikt.check();
    assert_eq!(
        utsikt.pings(),
        [ping],
        "the silence is counted from the ping"
    );
}

#[test]
fn a_ping_not_taken_in_10_minutes_is_not_responding_and_restarts_the_session_once() {
    let (utsikt, ping) = pinged();
    utsikt.minutes(9);
    utsikt.check();
    assert_eq!(utsikt.not_responding(), None, "9 minutes");
    utsikt.minutes(1);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New, Conversation::Latest]);
    let run = utsikt.hub.run_of(&name("utsikt")).unwrap();
    assert!(
        matches!(&run, Run::Running { id, .. } if id.0 == "run-2"),
        "{run:?}"
    );
    assert_eq!(
        utsikt.told_coordinator(),
        [
            format!(
                "utsikt is not responding: it didn't take Ludwig's message {ping} within 10 \
                 minutes. Ludwig restarts its session with its conversation."
            ),
            "Ludwig restarted the session of utsikt with its conversation.".to_owned(),
        ]
    );
    let shown = NotResponding {
        since: "22 Dec 14:40".into(),
        ping,
        restart: RestartShown::Restarted {
            at: "22 Dec 14:40".into(),
        },
    };
    assert_eq!(utsikt.not_responding(), Some(shown.clone()));
    utsikt.minutes(5);
    utsikt.check();
    assert_eq!(utsikt.starts().len(), 2, "once");
    assert_eq!(
        utsikt.not_responding(),
        Some(shown),
        "until its session is heard"
    );
    utsikt.told(Reported::Started);
    utsikt.check();
    assert_eq!(utsikt.not_responding(), None);
    assert_eq!(utsikt.told_coordinator().len(), 2);
}

#[test]
fn restarted_is_shown_for_10_minutes_when_nothing_is_heard() {
    let (utsikt, _) = pinged();
    utsikt.minutes(10);
    utsikt.check();
    utsikt.minutes(9);
    utsikt.check();
    assert!(utsikt.not_responding().is_some(), "9 minutes");
    utsikt.minutes(1);
    utsikt.check();
    assert_eq!(utsikt.not_responding(), None);
    assert_eq!(utsikt.starts().len(), 2);
}

#[test]
fn a_second_within_the_hour_is_not_restarted_and_only_shown() {
    let (utsikt, first) = pinged();
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.starts().len(), 2);
    // The new run's session is heard from at 14:41, and doesn't take the first ping.
    utsikt.minutes(1);
    utsikt.told(Reported::Doing(Doing::Idle));
    utsikt.minutes(15);
    utsikt.check();
    let pings = utsikt.pings();
    let [_, second] = pings[..] else {
        panic!("{pings:?}");
    };
    assert_ne!(second, first);
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.starts().len(), 2, "not again within the hour");
    let shown = NotResponding {
        since: "22 Dec 15:06".into(),
        ping: second,
        restart: RestartShown::NotAgain {
            last: "22 Dec 14:40".into(),
        },
    };
    assert_eq!(utsikt.not_responding(), Some(shown));
    let told = utsikt.told_coordinator();
    assert_eq!(
        told.last().unwrap(),
        &format!(
            "utsikt is not responding: it didn't take Ludwig's message {second} within 10 \
             minutes. Ludwig restarted its session less than an hour ago, so it doesn't again: \
             see to it."
        )
    );
    assert_eq!(told.len(), 3);
    // An hour after the restart at 14:40, it is restarted after all.
    utsikt.minutes(33);
    utsikt.check();
    assert_eq!(utsikt.starts().len(), 2, "15:39 is 59 minutes after it");
    utsikt.minutes(1);
    utsikt.check();
    assert_eq!(utsikt.starts().len(), 3);
    let told = utsikt.told_coordinator();
    assert_eq!(
        told[3..],
        [
            format!(
                "utsikt is not responding: it didn't take Ludwig's message {second} within 10 \
                 minutes. Ludwig restarts its session with its conversation."
            ),
            "Ludwig restarted the session of utsikt with its conversation.".to_owned(),
        ]
    );
}

#[test]
fn a_session_that_ludwig_did_not_start_is_never_checked() {
    let utsikt = Checked::new();
    utsikt.hub.write_to(name("mdma"), "Hello".into()).unwrap();
    let mdma = Sender {
        id: "m".parse().unwrap(),
        dir: "/projects/mdma".into(),
        repo: name("mdma"),
    };
    let mdma = utsikt.hub.admit(&Door::Shared, mdma).unwrap();
    utsikt.hub.doing(&mdma, "Working".into()).unwrap();
    utsikt.minutes(90);
    utsikt.check();
    assert_eq!(utsikt.ludwig_wrote("mdma"), []);
    assert_eq!(utsikt.starts(), [Conversation::New]);
}

#[test]
fn a_restart_that_fails_is_told_as_such() {
    let (utsikt, _) = pinged();
    utsikt.minutes(10);
    utsikt.hub.refresh();
    let gone = runner::UnitsError("systemd is gone".into());
    utsikt.units.hide(&name("utsikt"), Some(gone));
    utsikt.hub.check_sessions().unwrap();
    let told = utsikt.told_coordinator();
    let last = told.last().unwrap();
    assert!(
        last.starts_with("Ludwig couldn't restart the session of utsikt: "),
        "{last}"
    );
    assert!(last.contains("systemd is gone"), "{last}");
    let shown = utsikt.not_responding().unwrap();
    assert!(
        matches!(&shown.restart, RestartShown::Failed { why } if why.contains("systemd is gone")),
        "{shown:?}"
    );
    // The run still runs, and is restarted an hour after the first try.
    utsikt.units.hide(&name("utsikt"), None);
    utsikt.minutes(59);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New], "59 minutes");
    utsikt.minutes(1);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New, Conversation::Latest]);
}

#[test]
fn a_restart_whose_session_fails_at_once_is_told_as_failed_and_its_lines_stay_on_the_deck() {
    let (utsikt, ping) = pinged();
    let at: DateTime<Utc> = "2026-12-22T14:40:00Z".parse().unwrap();
    let failed = runner::Run::Failed {
        at: Some(at + TimeDelta::seconds(4)),
        why: runner::Why::ExitCode(1),
        begun: Some(runner::Begun {
            conversation: Conversation::Latest,
            at,
        }),
        last: runner::Last(vec![
            "No conversation found to continue".into(),
            "<b>bold</b> [x](y)".into(),
        ]),
    };
    utsikt.units.ends_at_once(&name("utsikt"), Some(failed));
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New, Conversation::Latest]);
    let why = "it was started again, and failed at once: it ended with exit code 1; its last \
               lines are on its deck";
    let told = utsikt.told_coordinator();
    assert_eq!(
        told.last().unwrap(),
        &format!("Ludwig couldn't restart the session of utsikt: {why}")
    );
    for line in ["No conversation found", "<b>bold</b>"] {
        assert!(!told.iter().any(|text| text.contains(line)), "{line}");
    }
    assert!(
        !told
            .iter()
            .any(|text| text.contains("restarted the session"))
    );
    let shown = NotResponding {
        since: "22 Dec 14:40".into(),
        ping,
        restart: RestartShown::Failed { why: why.into() },
    };
    assert_eq!(utsikt.not_responding(), Some(shown));
    let restart = utsikt
        .hub
        .owner()
        .bus
        .last_restart(&name("utsikt"))
        .cloned();
    let ended = restart.unwrap().ended.unwrap().1;
    assert_eq!(
        ended,
        bus::Ended::Failed(why.into()),
        "the lines are no fact"
    );
}

#[test]
fn a_restart_whose_session_ends_at_once_is_no_restart() {
    let (utsikt, _) = pinged();
    utsikt
        .units
        .ends_at_once(&name("utsikt"), Some(runner::Run::Stopped));
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New, Conversation::Latest]);
    let why = "it was started again, and ended at once";
    assert_eq!(
        utsikt.told_coordinator().last().unwrap(),
        &format!("Ludwig couldn't restart the session of utsikt: {why}")
    );
    let shown = utsikt.not_responding().unwrap();
    assert_eq!(shown.restart, RestartShown::Failed { why: why.into() });
}

#[test]
fn processes_left_behind_for_a_while_are_waited_for() {
    let (utsikt, _) = pinged();
    utsikt.units.lingers(&name("utsikt"), 5);
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New, Conversation::Latest]);
    let told = utsikt.told_coordinator();
    assert_eq!(
        told.last().unwrap(),
        "Ludwig restarted the session of utsikt with its conversation."
    );
}

#[test]
fn processes_that_stay_behind_are_no_restart_and_said_so() {
    let (utsikt, ping) = pinged();
    utsikt.units.lingers(&name("utsikt"), usize::MAX);
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New], "never started again");
    let told = utsikt.told_coordinator();
    let why = "it was stopped, but left 2 processes behind for 60s; it wasn't started again";
    assert_eq!(
        told.last().unwrap(),
        &format!("Ludwig couldn't restart the session of utsikt: {why}")
    );
    let shown = NotResponding {
        since: "22 Dec 14:40".into(),
        ping,
        restart: RestartShown::Failed { why: why.into() },
    };
    assert_eq!(utsikt.not_responding(), Some(shown.clone()));
    utsikt.minutes(5);
    utsikt.check();
    assert_eq!(
        utsikt.not_responding(),
        Some(shown.clone()),
        "while nothing runs"
    );
    // An hour later nothing runs, so nothing is restarted: Ludwig never starts a session
    // by itself that doesn't run.
    utsikt.units.lingers(&name("utsikt"), 1);
    utsikt.minutes(60);
    utsikt.check();
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New]);
    assert_eq!(utsikt.not_responding(), Some(shown));
}

#[test]
fn a_daemon_that_starts_again_still_restarts_only_once_an_hour() {
    let (utsikt, first) = pinged();
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.starts().len(), 2);
    utsikt.minutes(1);
    let utsikt = utsikt.reopened();
    utsikt.told(Reported::Doing(Doing::Idle));
    // The first ping is still untaken.
    utsikt.minutes(15);
    utsikt.check();
    let pings = utsikt.pings();
    assert_eq!(pings.len(), 2, "{pings:?}");
    assert_eq!(pings[0], first);
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.starts().len(), 2, "14:40 was less than an hour ago");
    let shown = utsikt.not_responding().unwrap();
    assert_eq!(
        shown.restart,
        RestartShown::NotAgain {
            last: "22 Dec 14:40".into()
        }
    );
}

/// A daemon was cut off at 14:00 in a restart of utsikt's run-1, after its stop if
/// `stopped`; the next one opens `minutes` later.
fn cut_off(stopped: bool, minutes: i64) -> Checked {
    let utsikt = Checked::new();
    let now = *utsikt.clock.lock().unwrap();
    let facts = Bus::default().ludwig_restarts(name("utsikt"), "run-1".into(), now);
    utsikt.log.clone().append(&facts).unwrap();
    if stopped {
        runner::Units::stop(&utsikt.units, &name("utsikt")).unwrap();
    }
    utsikt.minutes(minutes);
    utsikt.reopened()
}

#[test]
fn a_restart_that_a_daemon_was_cut_off_in_is_ended_by_the_next() {
    for stopped in [true, false] {
        let utsikt = cut_off(stopped, 1);
        utsikt.check();
        assert_eq!(
            utsikt.starts(),
            [Conversation::New, Conversation::Latest],
            "stopped before: {stopped}"
        );
        assert_eq!(
            utsikt.told_coordinator(),
            ["Ludwig restarted the session of utsikt with its conversation."]
        );
        utsikt.minutes(1);
        utsikt.check();
        assert_eq!(utsikt.starts().len(), 2, "once");
    }
}

#[test]
fn a_cut_off_restart_that_the_operator_overruled_is_not_ended() {
    for stopped in [true, false] {
        let utsikt = cut_off(stopped, 1);
        if stopped {
            utsikt
                .hub
                .start(&name("utsikt"), Conversation::New)
                .unwrap();
        } else {
            let run = RunId("run-1".into());
            utsikt.hub.stop(&name("utsikt"), &run).unwrap();
        }
        utsikt.check();
        let starts = utsikt.starts();
        assert_eq!(starts.len(), 1 + usize::from(stopped), "{starts:?}");
        assert!(!starts.contains(&Conversation::Latest));
        assert_eq!(utsikt.told_coordinator(), Vec::<String>::new());
        let utsikt = utsikt.reopened();
        utsikt.check();
        assert_eq!(utsikt.starts(), starts, "nor by a daemon after it");
    }
}

#[test]
fn a_cut_off_restart_that_is_old_is_dropped_and_said() {
    let utsikt = cut_off(true, 11);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New]);
    assert_eq!(
        utsikt.told_coordinator(),
        [
            "Ludwig couldn't restart the session of utsikt: a daemon was cut off in it more \
             than 10 minutes ago, so Ludwig left it"
        ]
    );
    utsikt.check();
    assert_eq!(utsikt.told_coordinator().len(), 1, "once");
}

#[test]
fn a_cut_off_restart_waits_while_the_operator_has_the_session_open() {
    let utsikt = cut_off(false, 1);
    utsikt.units.joins(&name("utsikt"), true);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New]);
    assert_eq!(utsikt.told_coordinator(), Vec::<String>::new());
    utsikt.units.joins(&name("utsikt"), false);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New, Conversation::Latest]);
}

#[test]
fn a_session_that_the_operator_has_open_is_never_restarted() {
    let (utsikt, ping) = pinged();
    utsikt.units.joins(&name("utsikt"), true);
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New]);
    assert_eq!(
        utsikt.told_coordinator(),
        [format!(
            "utsikt is not responding: it didn't take Ludwig's message {ping} within 10 \
             minutes. The operator has its session open in a terminal, so Ludwig doesn't \
             restart it: see to it."
        )]
    );
    let shown = utsikt.not_responding().map(|shown| shown.restart);
    assert_eq!(shown, Some(RestartShown::Joined));
    utsikt.minutes(70);
    utsikt.check();
    assert_eq!(utsikt.starts().len(), 1, "while it is open");
    utsikt.units.joins(&name("utsikt"), false);
    utsikt.minutes(1);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New, Conversation::Latest]);
}

#[test]
fn a_session_that_can_t_be_told_to_be_open_or_not_is_not_restarted() {
    let (utsikt, ping) = pinged();
    utsikt.minutes(10);
    utsikt.hub.refresh();
    utsikt.units.cannot_tell_joined(Some("no /proc".into()));
    utsikt.hub.check_sessions().unwrap();
    assert_eq!(utsikt.starts(), [Conversation::New]);
    assert_eq!(
        utsikt.told_coordinator(),
        [format!(
            "utsikt is not responding: it didn't take Ludwig's message {ping} within 10 \
             minutes. Ludwig can't tell whether the operator has its session open in a \
             terminal (no /proc), so it doesn't restart it: see to it."
        )]
    );
    let shown = utsikt.not_responding().map(|shown| shown.restart);
    let why = "no /proc".to_owned();
    assert_eq!(shown, Some(RestartShown::CannotTell { why }));
    utsikt.units.cannot_tell_joined(None);
    utsikt.minutes(1);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New, Conversation::Latest]);
}

#[test]
fn a_ping_taken_before_a_waiting_restart_is_due_wins() {
    let (utsikt, ping) = pinged();
    utsikt.units.joins(&name("utsikt"), true);
    utsikt.minutes(10);
    utsikt.check();
    utsikt.units.joins(&name("utsikt"), false);
    utsikt.hub.take(&utsikt.session(), ping).unwrap();
    utsikt.minutes(1);
    utsikt.check();
    assert_eq!(utsikt.starts(), [Conversation::New]);
    assert_eq!(utsikt.not_responding(), None);
}

impl Checked {
    /// utsikt asks the operator, and is blocked on his answer.
    fn blocked_on_a_question(&self) -> MessageId {
        let session = self.session();
        let question = self
            .hub
            .ask(&session, Ask::new(None, "Which?"), vec![], None);
        let question = question.unwrap();
        let operator = WaitsOn::Operator;
        self.hub
            .blocked(&session, "Which?".into(), None, operator, None)
            .unwrap();
        question
    }

    /// utsikt asks the operator, and is blocked on his answer, which he gives a minute later.
    fn answered_while_blocked(&self) {
        let question = self.blocked_on_a_question();
        self.minutes(1);
        self.hub.reply(question, "That".into()).unwrap();
    }
}

#[test]
fn a_block_that_stands_15_minutes_after_the_answer_reaches_the_coordinator_once() {
    let utsikt = Checked::new();
    utsikt.answered_while_blocked();
    utsikt.minutes(14);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), Vec::<String>::new());
    utsikt.minutes(1);
    utsikt.check();
    let told = "utsikt is blocked: Which? (the operator answered; still blocked after 15 min)";
    assert_eq!(utsikt.told_coordinator(), [told]);
    utsikt.minutes(30);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), [told], "once per block");
}

#[test]
fn a_repo_that_goes_on_after_the_answer_is_no_news() {
    let utsikt = Checked::new();
    utsikt.answered_while_blocked();
    utsikt.minutes(5);
    assert!(utsikt.hub.unblocked(&utsikt.session(), None, None).unwrap());
    utsikt.minutes(30);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), Vec::<String>::new());
}

#[test]
fn a_block_whose_run_ended_after_the_answer_is_no_news() {
    let utsikt = Checked::new();
    utsikt.answered_while_blocked();
    utsikt.check();
    let run = RunId("run-1".into());
    utsikt.hub.stop(&name("utsikt"), &run).unwrap();
    utsikt.minutes(30);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), Vec::<String>::new());
}

const PUT_OFF: &str = "utsikt is blocked: Which? (the operator put off what it waits on)";
const ANSWERED: &str =
    "utsikt is blocked: Which? (the operator answered; still blocked after 15 min)";

#[test]
fn a_block_whose_question_is_put_off_after_reaches_the_coordinator_at_the_next_check() {
    let utsikt = Checked::new();
    let question = utsikt.blocked_on_a_question();
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), Vec::<String>::new(), "held");
    utsikt.minutes(1);
    utsikt.hub.later(question, true).unwrap();
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), [PUT_OFF]);
    utsikt.minutes(30);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), [PUT_OFF], "once per block");

    // Answered after all: that is news of its own, after the same wait.
    utsikt.hub.reply(question, "That".into()).unwrap();
    utsikt.minutes(14);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), [PUT_OFF]);
    utsikt.minutes(1);
    utsikt.check();
    utsikt.minutes(30);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), [PUT_OFF, ANSWERED]);
}

#[test]
fn news_of_a_block_that_could_not_be_told_is_told_at_the_next_check() {
    let utsikt = Checked::new();
    utsikt.answered_while_blocked();
    utsikt.minutes(15);
    utsikt.hub.refresh();
    utsikt.full.store(true, Ordering::SeqCst);
    assert!(utsikt.hub.check_sessions().is_err());
    utsikt.full.store(false, Ordering::SeqCst);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), [ANSWERED]);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), [ANSWERED]);
}

#[test]
fn a_block_said_on_a_question_already_put_off_is_told_once_by_the_repo() {
    let utsikt = Checked::new();
    let session = utsikt.session();
    let question = utsikt
        .hub
        .ask(&session, Ask::new(None, "Which?"), vec![], None);
    let question = question.unwrap();
    utsikt.hub.later(question, true).unwrap();
    utsikt.minutes(1);
    let operator = WaitsOn::Operator;
    utsikt
        .hub
        .blocked(&session, "Which?".into(), None, operator, None)
        .unwrap();
    utsikt.check();
    utsikt.minutes(30);
    utsikt.check();
    let view = utsikt.view();
    let to_coordinator = view.bus.messages.iter().filter(|m| m.to == name("ludwig"));
    let told: Vec<_> = to_coordinator
        .map(|m| (m.ludwig, m.text.as_str()))
        .collect();
    let said = "blocked: Which? (it waits on a question the operator put off)";
    assert_eq!(told, [(false, said)], "only the repo's own");
}

#[test]
fn news_of_a_block_is_not_told_again_by_a_daemon_that_starts_again() {
    let utsikt = Checked::new();
    let question = utsikt.blocked_on_a_question();
    utsikt.minutes(1);
    utsikt.hub.later(question, true).unwrap();
    utsikt.check();
    utsikt.hub.reply(question, "That".into()).unwrap();
    utsikt.minutes(15);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), [PUT_OFF, ANSWERED]);
    let utsikt = utsikt.reopened();
    utsikt.check();
    utsikt.minutes(30);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), [PUT_OFF, ANSWERED]);
}

impl Checked {
    /// utsikt replies to Ludwig's message.
    fn replies(&self, message: MessageId, text: &str) {
        let session = self.session();
        let reply = self.hub.reply_from(&session, message, text.into(), None);
        reply.unwrap();
    }

    /// Ludwig's follow-ups to utsikt: not its checks, of which one that is untaken brings
    /// one more.
    fn followed_up(&self) -> Vec<(MessageId, String)> {
        let wrote = self.ludwig_wrote("utsikt").into_iter();
        let followed = wrote.filter(|(_, text)| text.starts_with("About Ludwig's check"));
        followed.collect()
    }

    /// The one follow-up, which the test expects.
    fn follow_up(&self) -> (MessageId, String) {
        let followed = self.followed_up();
        let [follow_up] = &followed[..] else {
            panic!("{followed:?}");
        };
        follow_up.clone()
    }
}

/// What Ludwig asks again in its follow-up `id` to the check `ping`.
fn asked_again(ping: MessageId, what: &str, id: MessageId) -> String {
    format!(
        "About Ludwig's check {ping}: {what} Then reply with one word, what your repo \
         does: `ludwig reply {id} working`, `ludwig reply {id} blocked` or `ludwig reply {id} \
         idle`."
    )
}

const NOT_DOING: &str = "You said working, but no issue of yours is doing: set the one you \
                         work on to `status: doing` and run `ludwig doing --issue <N>`.";

#[test]
fn a_reply_that_fits_the_deck_is_no_news() {
    let (utsikt, ping) = pinged();
    utsikt.told(Reported::Doing(Doing::Idle));
    utsikt.replies(ping, " IDLE\n");
    utsikt.check();
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.followed_up(), []);
    assert_eq!(utsikt.told_coordinator(), Vec::<String>::new());

    let (utsikt, ping) = pinged();
    let session = utsikt.session();
    let on = WaitsOn::Repo(name("mdma"));
    let blocked = utsikt
        .hub
        .blocked(&session, "No h()".into(), None, on, None);
    blocked.unwrap();
    utsikt.replies(ping, "blocked");
    utsikt.check();
    // Once settled, what stands later is no matter of the check.
    assert!(utsikt.hub.unblocked(&session, None, None).unwrap());
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.followed_up(), []);
    assert_eq!(utsikt.told_coordinator(), Vec::<String>::new());
}

#[test]
fn a_reply_that_does_not_fit_is_asked_again_once_then_told_to_the_coordinator_once() {
    let (utsikt, ping) = pinged();
    utsikt.replies(ping, "working");
    utsikt.check();
    let (id, text) = utsikt.follow_up();
    assert_eq!(text, asked_again(ping, NOT_DOING, id));
    let incoming = utsikt.hub.next_message(&utsikt.session()).unwrap();
    assert_eq!((incoming.id, incoming.wants), (id, bus::Wants::Reply));
    utsikt.minutes(9);
    utsikt.check();
    assert_eq!(utsikt.follow_up().0, id, "once");
    assert_eq!(utsikt.told_coordinator(), Vec::<String>::new());
    utsikt.minutes(1);
    utsikt.check();
    let told = format!(
        "utsikt, on Ludwig's check {ping}: it says working, but no issue of it is doing; it \
         didn't make that true when Ludwig asked it again."
    );
    assert_eq!(utsikt.told_coordinator(), std::slice::from_ref(&told));
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), [told], "once");
    assert_eq!(utsikt.follow_up().0, id);
}

#[test]
fn a_repo_that_makes_its_reply_true_after_the_follow_up_is_no_news() {
    let (utsikt, ping) = pinged();
    utsikt.replies(ping, "blocked");
    utsikt.check();
    let (id, text) = utsikt.follow_up();
    let what = "You said blocked, but no block of yours stands: run `ludwig blocked --on \
                operator \"<why>\"` or `ludwig blocked --on <repo> \"<why>\"`, or without \
                `--on` if you wait on something else.";
    assert_eq!(text, asked_again(ping, what, id));
    let session = utsikt.session();
    let on = WaitsOn::Operator;
    let blocked = utsikt
        .hub
        .blocked(&session, "Which?".into(), None, on, None);
    blocked.unwrap();
    utsikt.minutes(10);
    utsikt.check();
    utsikt.minutes(10);
    utsikt.check();
    let to_coordinator = utsikt.told_coordinator();
    let about_check = to_coordinator.iter().filter(|text| text.contains("check"));
    assert_eq!(about_check.count(), 0, "{to_coordinator:?}");
}

#[test]
fn the_reply_to_the_follow_up_is_what_counts() {
    let (utsikt, ping) = pinged();
    utsikt.replies(ping, "working");
    utsikt.check();
    let (id, _) = utsikt.follow_up();
    utsikt.told(Reported::Doing(Doing::Idle));
    utsikt.replies(id, "idle");
    utsikt.check();
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), Vec::<String>::new());

    // One that still doesn't fit is told at once.
    let (utsikt, ping) = pinged();
    utsikt.replies(ping, "working");
    utsikt.check();
    let (id, _) = utsikt.follow_up();
    utsikt.replies(id, "yes");
    utsikt.check();
    let told = format!(
        "utsikt, on Ludwig's check {ping}: it replied `yes`, none of working, blocked or idle; \
         it didn't make that true when Ludwig asked it again."
    );
    assert_eq!(utsikt.told_coordinator(), [told]);
}

#[test]
fn a_reply_that_is_no_known_word_is_asked_again() {
    let (utsikt, ping) = pinged();
    utsikt.replies(ping, "  all good ");
    utsikt.check();
    let (id, text) = utsikt.follow_up();
    let what = "Ludwig doesn't know `all good`: the reply is one word, working, blocked or idle.";
    assert_eq!(text, asked_again(ping, what, id));
}

#[test]
fn idle_does_not_fit_what_waits_for_the_repo() {
    let (utsikt, ping) = pinged();
    utsikt.told(Reported::Doing(Doing::Idle));
    let hello = utsikt.hub.write_to(name("utsikt"), "Hello".into()).unwrap();
    utsikt.replies(ping, "idle");
    utsikt.check();
    let (id, text) = utsikt.follow_up();
    let what = format!(
        "You said idle, but messages {hello} wait for you: take them with `ludwig inbox`, and \
         reply."
    );
    assert_eq!(text, asked_again(ping, &what, id));
}

#[test]
fn a_daemon_that_starts_again_asks_again_and_tells_nothing_twice() {
    let (utsikt, ping) = pinged();
    utsikt.replies(ping, "working");
    utsikt.check();
    let follow_up = utsikt.follow_up();
    let utsikt = utsikt.reopened();
    utsikt.check();
    assert_eq!(utsikt.follow_up(), follow_up, "not asked twice");
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator().len(), 1);
    let utsikt = utsikt.reopened();
    utsikt.check();
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator().len(), 1, "not told twice");
}

#[test]
fn working_fits_an_issue_that_is_doing() {
    use checks::{Asked, Misfit, Stands, misfit};
    let said = |word: &str| word.parse::<bus::Said>().unwrap();
    let doing = Stands {
        doing: vec!["#4".parse().unwrap()],
        ..Default::default()
    };
    assert_eq!(misfit(Some(&said("Working")), &doing, Asked::Not), None);
    let idle = misfit(Some(&said("idle")), &doing, Asked::Not);
    assert_eq!(idle, Some(Misfit::NotIdle(doing.clone())));
    let nothing = Stands::default();
    let working = misfit(Some(&said("working")), &nothing, Asked::Not);
    assert_eq!(working, Some(Misfit::NotDoing));
    assert_eq!(misfit(Some(&said("idle")), &nothing, Asked::Not), None);
    assert_eq!(misfit(None, &nothing, Asked::Not), Some(Misfit::NoReply));
}

impl Checked {
    /// The checks that Ludwig hasn't settled nor told.
    fn open_checks(&self) -> usize {
        self.hub.owner().bus.open_pings().count()
    }

    /// utsikt is blocked on something that is neither the operator nor a repo.
    fn blocked_on_something(&self) {
        let session = self.session();
        let on = WaitsOn::Something;
        let blocked = self.hub.blocked(&session, "No net".into(), None, on, None);
        blocked.unwrap();
    }

    /// What Ludwig told the coordinator of checks.
    fn told_of_checks(&self) -> Vec<String> {
        let told = self.told_coordinator().into_iter();
        told.filter(|text| text.contains("Ludwig's check"))
            .collect()
    }
}

#[test]
fn a_check_taken_without_a_reply_is_asked_again_then_told() {
    let (utsikt, ping) = pinged();
    utsikt.hub.take(&utsikt.session(), ping).unwrap();
    utsikt.minutes(9);
    utsikt.check();
    assert_eq!(utsikt.followed_up(), []);
    utsikt.minutes(1);
    utsikt.check();
    let (id, text) = utsikt.follow_up();
    let what = "You took it, but didn't reply.";
    assert_eq!(text, asked_again(ping, what, id));
    utsikt.minutes(10);
    utsikt.check();
    let told = format!(
        "utsikt, on Ludwig's check {ping}: it took it, but gave no reply; it didn't make that \
         true when Ludwig asked it again."
    );
    assert_eq!(utsikt.told_coordinator(), [told]);
    assert_eq!(utsikt.open_checks(), 0);
}

#[test]
fn every_check_ends_and_what_comes_after_is_not_read() {
    // Untaken: not responding, which the coordinator hears of; the check ends.
    let (utsikt, ping) = pinged();
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.open_checks(), 0);
    let not_responding = utsikt.told_coordinator();
    utsikt.replies(ping, "working");
    utsikt.minutes(1);
    utsikt.check();
    assert_eq!(utsikt.followed_up(), [], "a late reply is not read");
    assert_eq!(utsikt.told_coordinator(), not_responding);

    // Settled: it fits.
    let (utsikt, ping) = pinged();
    utsikt.told(Reported::Doing(Doing::Idle));
    utsikt.replies(ping, "idle");
    utsikt.check();
    assert_eq!(utsikt.open_checks(), 0);

    // Told: a reply to the follow-up after that is not read.
    let (utsikt, ping) = pinged();
    utsikt.replies(ping, "working");
    utsikt.check();
    let (id, _) = utsikt.follow_up();
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.open_checks(), 0);
    let told = utsikt.told_coordinator();
    utsikt.replies(id, "yes");
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), told);
}

#[test]
fn a_session_that_ended_gets_no_follow_up_and_the_coordinator_hears_at_once() {
    let (utsikt, ping) = pinged();
    utsikt.replies(ping, "working");
    utsikt.minutes(1);
    let run = RunId("run-1".into());
    utsikt.hub.stop(&name("utsikt"), &run).unwrap();
    utsikt.check();
    assert_eq!(utsikt.followed_up(), []);
    let told = format!(
        "utsikt, on Ludwig's check {ping}: it says working, but no issue of it is doing; its \
         session ended before Ludwig could ask again."
    );
    assert_eq!(utsikt.told_coordinator(), [told]);
    assert_eq!(utsikt.open_checks(), 0);
}

const WAITS_ON_UNKNOWN: &str = "You said blocked, but Ludwig doesn't know what your block \
     waits on: if it waits for the operator's answer, run `ludwig blocked --on operator \
     \"<why>\"`; if for another repo, `ludwig blocked --on <repo> \"<why>\"`; if for neither, \
     leave it as it is.";

#[test]
fn a_block_on_something_is_asked_what_it_waits_on_once_and_never_told() {
    for kept in ["blocked", "other"] {
        let (utsikt, ping) = pinged();
        utsikt.blocked_on_something();
        utsikt.replies(ping, "blocked");
        utsikt.check();
        let (id, text) = utsikt.follow_up();
        assert_eq!(text, asked_again(ping, WAITS_ON_UNKNOWN, id));
        utsikt.replies(id, kept);
        utsikt.check();
        utsikt.minutes(10);
        utsikt.check();
        assert_eq!(utsikt.told_of_checks(), Vec::<String>::new(), "{kept}");
        assert_eq!(utsikt.open_checks(), 0);
    }

    // Kept without a reply: settled all the same.
    let (utsikt, ping) = pinged();
    utsikt.blocked_on_something();
    utsikt.replies(ping, "blocked");
    utsikt.check();
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.told_of_checks(), Vec::<String>::new());
    assert_eq!(utsikt.open_checks(), 0);
}

impl Checked {
    /// utsikt's run stops, a minute on.
    fn run_ends(&self) {
        self.minutes(1);
        let run = RunId("run-1".into());
        self.hub.stop(&name("utsikt"), &run).unwrap();
    }
}

#[test]
fn a_check_whose_session_ended_before_it_was_taken_is_told_at_once() {
    let (utsikt, ping) = pinged();
    utsikt.run_ends();
    utsikt.check();
    let told =
        format!("utsikt, on Ludwig's check {ping}: its session ended before it took the check.");
    assert_eq!(utsikt.told_coordinator(), std::slice::from_ref(&told));
    assert_eq!(utsikt.open_checks(), 0);
    utsikt.minutes(10);
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), [told], "once");
}

#[test]
fn a_session_that_ends_while_a_follow_up_waits_is_told_at_once() {
    let (utsikt, ping) = pinged();
    utsikt.replies(ping, "working");
    utsikt.check();
    utsikt.follow_up();
    utsikt.run_ends();
    utsikt.check();
    let told = format!(
        "utsikt, on Ludwig's check {ping}: it says working, but no issue of it is doing; its \
         session ended before it replied to Ludwig's follow-up."
    );
    assert_eq!(utsikt.told_coordinator(), [told]);
    assert_eq!(utsikt.open_checks(), 0);
}

#[test]
fn a_daemon_that_starts_again_after_the_session_ended_tells_once() {
    let (utsikt, ping) = pinged();
    utsikt.run_ends();
    let utsikt = utsikt.reopened();
    utsikt.check();
    let told =
        format!("utsikt, on Ludwig's check {ping}: its session ended before it took the check.");
    assert_eq!(utsikt.told_coordinator(), std::slice::from_ref(&told));
    let utsikt = utsikt.reopened();
    utsikt.check();
    assert_eq!(utsikt.told_coordinator(), [told], "once");
}

#[test]
fn a_check_s_run_runs_only_while_the_run_that_it_was_for_runs() {
    use checks::Run;
    let at = |minute: i64| {
        Utc.with_ymd_and_hms(2026, 12, 29, 14, 0, 0).unwrap() + TimeDelta::minutes(minute)
    };
    let running = |since| runner::Run::Running {
        id: RunId("run-1".into()),
        since,
        usage: Default::default(),
        dir: "/projects/utsikt".into(),
        limit: Bytes::gb(8),
        isolated: true,
    };
    let started = running(at(0));
    assert_eq!(Run::of(Ok(Some(&started)), at(30)), Some(Run::Runs));
    let newer = running(at(31));
    assert_eq!(Run::of(Ok(Some(&newer)), at(30)), Some(Run::Ended));
    assert_eq!(
        Run::of(Ok(Some(&runner::Run::Stopped)), at(30)),
        Some(Run::Ended)
    );
    assert_eq!(Run::of(Ok(None), at(30)), Some(Run::Ended));
    assert_eq!(
        Run::of(Err(crate::runs::Stale), at(30)),
        None,
        "can't be told"
    );
}

impl Checked {
    /// The daemon starts again, and hasn't looked at what runs yet.
    fn reopened_unlooked(self) -> Self {
        let hub = Self::open(&self.log, &self.full, &self.units, &self.clock);
        Self { hub, ..self }
    }
}

#[test]
fn a_check_waits_while_no_look_has_read_its_run() {
    let (utsikt, ping) = pinged();
    utsikt.replies(ping, "working");
    utsikt.minutes(1);
    let utsikt = utsikt.reopened_unlooked();
    utsikt.hub.check_sessions().unwrap();
    assert_eq!(
        utsikt.told_coordinator(),
        Vec::<String>::new(),
        "before the first look"
    );
    assert_eq!(utsikt.followed_up(), []);
    assert_eq!(utsikt.open_checks(), 1);

    utsikt
        .units
        .fail(Some(runner::UnitsError("no systemd".into())));
    let utsikt = utsikt.reopened();
    utsikt.hub.check_sessions().unwrap();
    assert_eq!(
        utsikt.told_coordinator(),
        Vec::<String>::new(),
        "a failed first look"
    );
    assert_eq!(utsikt.open_checks(), 1);

    utsikt.units.fail(None);
    utsikt.check();
    assert!(utsikt.follow_up().1.contains("You said working"));
}
