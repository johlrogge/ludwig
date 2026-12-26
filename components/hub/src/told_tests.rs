//! What the hooks of a session in a sandbox report: in memory, with a clock that the tests
//! move.

use super::*;
use ::sessions::{Doing, Listed, MemorySessions, Session as Listing};
use fact_log::MemoryLog;
use file_store::MemoryStorage;
use issue::MemoryFiles;
use repos::{Bytes, Repo};
use runner::MemoryUnits;

fn name(name: &str) -> RepoName {
    name.parse().unwrap()
}

/// A hub that manages utsikt, whose session runs in a sandbox and was started at 14:00.
struct Sandboxed {
    hub: Hub,
    sessions: MemorySessions,
    units: MemoryUnits,
    clock: Arc<Mutex<DateTime<Utc>>>,
    /// The last report of each session.
    sequences: Mutex<BTreeMap<bus::SessionId, u64>>,
}

impl Sandboxed {
    fn new() -> Self {
        let clock = Arc::new(Mutex::new("2026-12-22T14:00:00Z".parse().unwrap()));
        let read = clock.clone();
        let now = move || *read.lock().unwrap();
        let units = MemoryUnits::new(now.clone());
        let utsikt = Repo {
            name: name("utsikt"),
            dir: "/projects/utsikt".into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color: None,
            commands: Default::default(),
        };
        let sessions = MemorySessions::default();
        let watch = Watch::new(sessions.clone(), |dir| {
            let name = dir.file_name().and_then(|name| name.to_str());
            Ok(name.map(|name| name.parse().unwrap()))
        });
        let hub = Hub::open(
            MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(vec![utsikt], units.clone()),
            watch,
            crate::Files::memory(MemoryFiles::default()),
            crate::Stores::in_memory(),
            vec![],
        )
        .unwrap();
        hub.start(&name("utsikt"), Conversation::New).unwrap();
        let sandboxed = Self {
            hub,
            sessions,
            units,
            clock,
            sequences: Mutex::default(),
        };
        sandboxed.tick(1);
        sandboxed
    }

    fn tick(&self, seconds: i64) {
        *self.clock.lock().unwrap() += TimeDelta::seconds(seconds);
    }

    /// Through utsikt's own door, or the shared socket.
    fn session(&self, id: &str, door: &Door) -> Speaker {
        let claim = Sender {
            id: id.parse().unwrap(),
            dir: "/projects/utsikt".into(),
            repo: name("utsikt"),
        };
        self.hub.admit(door, claim).unwrap()
    }

    fn proven(&self, id: &str) -> Speaker {
        self.session(id, &Door::Of(name("utsikt")))
    }

    /// Claude Code outside lists these sessions of utsikt, as it would one opened by hand.
    fn listed(&self, sessions: &[(&str, Doing)]) {
        let sessions = sessions.iter().map(|(id, doing)| Listing {
            id: id.parse().unwrap(),
            dir: "/projects/utsikt".into(),
            doing: Some(doing.clone()),
        });
        let sessions = sessions.collect();
        self.sessions.now_run(Listed {
            sessions,
            unreadable: 0,
        });
        self.hub.refresh_sessions();
    }

    fn view(&self) -> Arc<View> {
        self.hub.subscribe().unwrap().borrow().clone()
    }

    fn activity(&self, id: &str) -> Activity {
        let view = self.view();
        let session = view
            .bus
            .sessions
            .iter()
            .find(|s| String::from(s.id.clone()) == id);
        session.unwrap().activity.clone()
    }

    /// What the deck says utsikt does now.
    fn now(&self) -> RepoNow {
        self.view().decks[0].now.doing.clone()
    }

    /// How many questions the deck says wait for the operator.
    fn questions(&self) -> usize {
        self.view().decks[0].now.questions
    }

    /// The session of utsikt has used this much processor time so far, at a look.
    fn used(&self, millis: u64) {
        let usage = runner::Usage {
            cpu: std::time::Duration::from_millis(millis),
            ..runner::Usage::default()
        };
        self.units.uses(&name("utsikt"), usage);
        self.hub.refresh();
    }

    fn doing(&self) -> Option<String> {
        self.view().decks[0]
            .doing
            .as_ref()
            .map(|now| now.text.clone())
    }

    /// The next report of the session, none missed.
    fn told(&self, speaker: &Speaker, reported: Reported) {
        let mut sequences = self.sequences.lock().unwrap();
        let sequence = sequences.entry(speaker.session().clone()).or_default();
        *sequence += 1;
        self.hub.told(speaker, reported, *sequence, None).unwrap();
    }
}

fn runs(doing: Doing) -> Activity {
    Activity::Runs(doing)
}

fn waiting(what: &str) -> Doing {
    Doing::Waiting {
        what: Some(what.into()),
    }
}

#[test]
fn a_session_in_a_sandbox_shows_what_its_hooks_report() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.tick(1);
    utsikt.listed(&[]);
    assert_eq!(utsikt.activity("a"), Activity::Unknown { ran: true });
    for (reported, shown) in [
        (Reported::Started, Activity::Unknown { ran: true }),
        (Reported::Doing(Doing::Working), runs(Doing::Working)),
        (
            Reported::Doing(waiting("Allow Bash?")),
            runs(waiting("Allow Bash?")),
        ),
        (Reported::Doing(Doing::Idle), runs(Doing::Idle)),
        (Reported::Ended, Activity::Ended),
    ] {
        utsikt.tick(1);
        utsikt.told(&a, reported);
        assert_eq!(utsikt.activity("a"), shown);
        utsikt.tick(1);
        utsikt.listed(&[]);
        assert_eq!(
            utsikt.activity("a"),
            shown,
            "a look that can't see it tells nothing"
        );
    }
}

fn agent(id: &str, runs: bool) -> Reported {
    Reported::Agent {
        id: id.into(),
        runs,
    }
}

#[test]
fn a_subagent_s_report_leaves_what_the_session_does_as_it_was() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.told(&a, agent("x", true));
    assert_eq!(utsikt.activity("a"), Activity::Unknown { ran: true });
    utsikt.tick(1);
    utsikt.told(&a, Reported::Doing(Doing::Idle));
    utsikt.tick(1);
    utsikt.hub.doing(&a, "Waiting for a minion".into()).unwrap();
    utsikt.tick(1);
    utsikt.told(&a, agent("x", false));
    utsikt.told(&a, agent("never-began", false));
    assert_eq!(utsikt.activity("a"), runs(Doing::Idle));
    assert_eq!(
        utsikt.doing().as_deref(),
        Some("Waiting for a minion"),
        "it was idle before it said so, and still is"
    );
}

#[test]
fn whichever_is_newer_counts_the_look_or_the_report() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.told(&a, Reported::Doing(Doing::Working));
    utsikt.tick(1);
    utsikt.listed(&[("a", Doing::Idle)]);
    assert_eq!(utsikt.activity("a"), runs(Doing::Idle));
    utsikt.tick(1);
    utsikt.told(&a, Reported::Doing(waiting("Allow?")));
    assert_eq!(utsikt.activity("a"), runs(waiting("Allow?")));
}

#[test]
fn what_a_session_in_a_sandbox_does_clears_once_it_reports_idle() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.told(&a, Reported::Doing(Doing::Idle));
    utsikt.tick(1);
    utsikt.hub.doing(&a, "Writing the guide".into()).unwrap();
    utsikt.tick(1);
    utsikt.told(&a, Reported::Doing(Doing::Working));
    utsikt.listed(&[]);
    assert_eq!(utsikt.doing().as_deref(), Some("Writing the guide"));
    utsikt.tick(1);
    utsikt.told(&a, Reported::Doing(Doing::Idle));
    assert_eq!(utsikt.doing(), None);
}

#[test]
fn a_report_counts_only_through_its_repo_s_own_door_and_while_its_run_runs() {
    let utsikt = Sandboxed::new();
    let claimed = utsikt.session("a", &Door::Shared);
    let refused = utsikt
        .hub
        .told(&claimed, Reported::Doing(Doing::Working), 1, None);
    assert!(matches!(
        refused,
        Err(HubError::Doing(DoingError::NotOwnDoor))
    ));

    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    let unfit = Reported::Doing(waiting("Allow\nBash?"));
    let refused = utsikt.hub.told(&a, unfit, 1, None);
    assert!(matches!(
        refused,
        Err(HubError::Doing(DoingError::Unprintable(_)))
    ));
    utsikt.told(&a, Reported::Doing(Doing::Working));
    utsikt.tick(1);
    utsikt.listed(&[]);
    assert_eq!(utsikt.activity("a"), runs(Doing::Working));
    let run = utsikt.hub.run_of(&name("utsikt")).unwrap();
    let Run::Running { id, .. } = run else {
        panic!("{run:?}");
    };
    utsikt.hub.stop(&name("utsikt"), &id).unwrap();
    assert_eq!(utsikt.activity("a"), Activity::Ended);
    utsikt.tick(1);
    utsikt
        .hub
        .start(&name("utsikt"), Conversation::New)
        .unwrap();
    assert_eq!(utsikt.activity("a"), Activity::Ended, "of the run before");
}

#[test]
fn missed_reports_are_a_problem_while_they_are_missing() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    let at = |time: &str| format!("2026-12-22T{time}:00Z").parse().unwrap();
    let missed = |count, since| {
        Some(Missed {
            count,
            since: at(since),
        })
    };
    let working = || Reported::Doing(Doing::Working);
    let problem = |utsikt: &Sandboxed| utsikt.view().problem.clone();
    // The first report that comes: what the session counted.
    utsikt
        .hub
        .told(&a, working(), 4, missed(3, "14:02"))
        .unwrap();
    let three = "utsikt: 3 reports missed since 14:02";
    assert_eq!(problem(&utsikt).as_deref(), Some(three));
    utsikt
        .hub
        .told(&a, working(), 5, missed(3, "14:02"))
        .unwrap();
    assert_eq!(problem(&utsikt).as_deref(), Some(three), "for a while");
    // 6 came, but its reply was lost: the session counts it, the daemon doesn't.
    utsikt
        .hub
        .told(&a, working(), 6, missed(3, "14:02"))
        .unwrap();
    utsikt
        .hub
        .told(&a, working(), 7, missed(4, "14:02"))
        .unwrap();
    assert_eq!(
        problem(&utsikt).as_deref(),
        Some(three),
        "nothing counted twice"
    );
    utsikt
        .hub
        .told(&a, working(), 7, missed(4, "14:02"))
        .unwrap();
    assert_eq!(
        problem(&utsikt).as_deref(),
        Some(three),
        "nor a report sent twice"
    );
    // 8 never came.
    utsikt
        .hub
        .told(&a, working(), 9, missed(5, "14:02"))
        .unwrap();
    let four = "utsikt: 4 reports missed since 14:02";
    assert_eq!(problem(&utsikt).as_deref(), Some(four));

    let b = utsikt.proven("b");
    utsikt.hub.arrive(&b).unwrap();
    utsikt.hub.told(&b, working(), 1, None).unwrap();
    assert_eq!(problem(&utsikt).as_deref(), Some(four));
    utsikt.tick(60 * 7);
    utsikt
        .hub
        .told(&b, working(), 3, missed(1, "14:07"))
        .unwrap();
    let both = format!("{four}\nutsikt: 1 report missed since 14:07");
    assert_eq!(problem(&utsikt), Some(both));
    utsikt
        .hub
        .told(&a, Reported::Ended, 10, missed(5, "14:02"))
        .unwrap();
    let one = "utsikt: 1 report missed since 14:07";
    assert_eq!(problem(&utsikt).as_deref(), Some(one));
}

/// Session a of utsikt, which reported 1 at 14:00:01 and missed 2: 3 came at 14:01:01.
fn one_gap() -> (Sandboxed, Speaker) {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.hub.told(&a, working(), 1, None).unwrap();
    utsikt.tick(60);
    utsikt.hub.told(&a, working(), 3, None).unwrap();
    assert_eq!(problem(&utsikt).as_deref(), Some(ONE_AT_14_01));
    (utsikt, a)
}

const ONE_AT_14_01: &str = "utsikt: 1 report missed since 14:01";

fn working() -> Reported {
    Reported::Doing(Doing::Working)
}

fn problem(utsikt: &Sandboxed) -> Option<String> {
    utsikt.view().problem.clone()
}

#[test]
fn missed_reports_clear_once_reports_kept_coming_for_10_minutes() {
    let (utsikt, a) = one_gap();
    for sequence in 4..=12 {
        utsikt.tick(60);
        utsikt.hub.told(&a, working(), sequence, None).unwrap();
        assert_eq!(problem(&utsikt).as_deref(), Some(ONE_AT_14_01));
    }
    utsikt.tick(60);
    assert_eq!(problem(&utsikt), None);
}

#[test]
fn missed_reports_do_not_clear_at_9_59() {
    let (utsikt, a) = one_gap();
    utsikt.tick(1);
    utsikt.hub.told(&a, working(), 4, None).unwrap();
    utsikt.tick(10 * 60 - 2);
    assert_eq!(problem(&utsikt).as_deref(), Some(ONE_AT_14_01));
    utsikt.tick(1);
    assert_eq!(problem(&utsikt), None);
}

#[test]
fn missed_reports_do_not_clear_without_a_report_after_the_gap() {
    let (utsikt, a) = one_gap();
    utsikt.tick(60 * 60);
    assert_eq!(problem(&utsikt).as_deref(), Some(ONE_AT_14_01));
    utsikt.hub.told(&a, working(), 3, None).unwrap();
    assert_eq!(
        problem(&utsikt).as_deref(),
        Some(ONE_AT_14_01),
        "nor with one sent twice"
    );
    utsikt.hub.told(&a, working(), 4, None).unwrap();
    assert_eq!(problem(&utsikt), None);
}

#[test]
fn what_a_session_counted_clears_10_minutes_after_its_since() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    let since = "2026-12-22T14:00:00Z".parse().unwrap();
    let missed = Some(Missed { count: 2, since });
    utsikt.tick(5 * 60);
    utsikt.hub.told(&a, working(), 3, missed).unwrap();
    let two = "utsikt: 2 reports missed since 14:00";
    assert_eq!(problem(&utsikt).as_deref(), Some(two));
    utsikt.tick(5 * 60);
    assert_eq!(problem(&utsikt).as_deref(), Some(two), "no report after it");
    utsikt.hub.told(&a, working(), 4, missed).unwrap();
    assert_eq!(problem(&utsikt), None);
}

#[test]
fn a_new_gap_after_the_line_cleared_brings_a_new_line() {
    let (utsikt, a) = one_gap();
    utsikt.tick(60);
    utsikt.hub.told(&a, working(), 4, None).unwrap();
    utsikt.tick(10 * 60);
    assert_eq!(problem(&utsikt), None);
    // 5 and 6 never came; the session counted them, and 2, since 14:00.
    let since = "2026-12-22T14:00:30Z".parse().unwrap();
    let missed = Some(Missed { count: 3, since });
    utsikt.hub.told(&a, working(), 7, missed).unwrap();
    let two = "utsikt: 2 reports missed since 14:12";
    assert_eq!(problem(&utsikt).as_deref(), Some(two));
    // Another gap while it shows adds to it.
    utsikt.tick(60);
    utsikt.hub.told(&a, working(), 9, None).unwrap();
    let three = "utsikt: 3 reports missed since 14:12";
    assert_eq!(problem(&utsikt).as_deref(), Some(three));
}

#[test]
fn missed_reports_of_a_session_that_ended_are_no_problem() {
    let (utsikt, a) = one_gap();
    utsikt.tick(1);
    utsikt.hub.told(&a, Reported::Ended, 4, None).unwrap();
    assert_eq!(problem(&utsikt), None);
    utsikt.tick(60 * 60);
    assert_eq!(problem(&utsikt), None);
}

#[test]
fn a_report_is_never_stored() {
    let log = MemoryLog::default();
    let clock = Arc::new(Mutex::new("2026-12-22T14:00:00Z".parse().unwrap()));
    let read = clock.clone();
    let hub = Hub::open(
        log.clone(),
        FileStore::new(MemoryStorage::default()),
        move || *read.lock().unwrap(),
        Utc,
        Runner::new(vec![], MemoryUnits::new(move || *clock.lock().unwrap())),
        Watch::new(MemorySessions::default(), |_| Ok(None)),
        crate::Files::memory(MemoryFiles::default()),
        crate::Stores::in_memory(),
        vec![],
    )
    .unwrap();
    let claim = Sender {
        id: "a".parse().unwrap(),
        dir: "/projects/utsikt".into(),
        repo: name("utsikt"),
    };
    let a = hub.admit(&Door::Of(name("utsikt")), claim).unwrap();
    hub.arrive(&a).unwrap();
    let facts = log.read().unwrap().len();
    hub.told(&a, Reported::Doing(Doing::Working), 1, None)
        .unwrap();
    hub.told(&a, Reported::Ended, 2, None).unwrap();
    assert_eq!(log.read().unwrap().len(), facts);
}

fn works(minutes: i64, agents: usize) -> RepoNow {
    RepoNow::Working {
        minutes,
        agents,
        outside: false,
    }
}

fn idle(since: &str) -> RepoNow {
    RepoNow::Idle {
        since: since.into(),
    }
}

#[test]
fn a_deck_says_what_its_repo_does_now_and_since_when() {
    let utsikt = Sandboxed::new();
    let unknown = RepoNow::Unknown {
        since: "14:00".into(),
    };
    assert_eq!(utsikt.now(), unknown, "nothing told yet");
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.told(&a, Reported::Started);
    assert_eq!(
        utsikt.now(),
        unknown,
        "it runs, but what it does isn't told"
    );
    utsikt.told(&a, Reported::Doing(Doing::Working));
    utsikt.tick(12 * 60);
    utsikt.hub.refresh();
    assert_eq!(utsikt.now(), works(12, 0));
    utsikt.told(&a, agent("x", true));
    utsikt.told(&a, agent("y", true));
    utsikt.told(&a, agent("y", true));
    utsikt.told(&a, Reported::Doing(Doing::Idle));
    assert_eq!(utsikt.now(), works(12, 2), "its subagents work on");
    utsikt.tick(60);
    utsikt.told(&a, agent("y", false));
    utsikt.told(&a, agent("y", false));
    assert_eq!(
        utsikt.now(),
        works(13, 1),
        "an end that didn't begin is none"
    );
    utsikt.told(&a, agent("x", false));
    assert_eq!(utsikt.now(), idle("14:13"));
    utsikt.tick(5 * 60);
    utsikt.told(&a, Reported::Doing(Doing::Working));
    assert_eq!(utsikt.now(), works(0, 0), "a new turn after idle");
    utsikt.told(&a, Reported::Doing(waiting("Allow Bash?")));
    let allow = RepoNow::Waiting {
        what: "Allow Bash?".into(),
    };
    assert_eq!(utsikt.now(), allow);
    utsikt.told(&a, Reported::Doing(Doing::Waiting { what: None }));
    let terminal = RepoNow::Waiting {
        what: "something in its terminal".into(),
    };
    assert_eq!(utsikt.now(), terminal);
    utsikt.told(&a, agent("z", true));
    utsikt.told(&a, Reported::Ended);
    assert_eq!(
        utsikt.now(),
        unknown_since("14:18"),
        "it ended, its run not yet"
    );
    let Run::Running { id, .. } = utsikt.hub.run_of(&name("utsikt")).unwrap() else {
        panic!("it doesn't run");
    };
    utsikt.hub.stop(&name("utsikt"), &id).unwrap();
    utsikt.listed(&[]);
    assert_eq!(utsikt.now(), RepoNow::NotRunning);
}

fn unknown_since(since: &str) -> RepoNow {
    RepoNow::Unknown {
        since: since.into(),
    }
}

#[test]
fn a_question_for_the_operator_is_counted_beside_what_the_repo_does() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.told(&a, Reported::Doing(Doing::Working));
    let to_mdma = utsikt
        .hub
        .ask(
            &a,
            bus::Ask::new(Some(name("mdma")), "Which port?"),
            vec![],
            None,
        )
        .unwrap();
    utsikt.hub.answer_to(&a, to_mdma).unwrap();
    assert_eq!(utsikt.questions(), 0, "a question to a repo is not");
    let question = utsikt
        .hub
        .ask(&a, bus::Ask::new(None, "Merge it?"), vec![], None)
        .unwrap();
    utsikt.hub.answer_to(&a, question).unwrap();
    assert_eq!(
        (utsikt.now(), utsikt.questions()),
        (works(0, 0), 1),
        "it works on while it waits for the answer"
    );
    utsikt.tick(60);
    utsikt.told(&a, Reported::Doing(Doing::Idle));
    assert_eq!((utsikt.now(), utsikt.questions()), (idle("14:01"), 1));
    utsikt.told(&a, Reported::Doing(Doing::Waiting { what: None }));
    let stuck = RepoNow::Waiting {
        what: "something in its terminal".into(),
    };
    assert_eq!(utsikt.now(), stuck, "a prompt blocks it");
    utsikt.hub.reply(question, "Yes".into()).unwrap();
    assert_eq!(utsikt.questions(), 0);
}

#[test]
fn processor_time_says_it_works_but_never_that_it_is_idle() {
    let utsikt = Sandboxed::new();
    utsikt.used(500);
    assert_eq!(utsikt.now(), unknown_since("14:00"), "too little to tell");
    utsikt.tick(2);
    utsikt.used(2_000);
    assert_eq!(utsikt.now(), works(0, 0), "a build, before any hook");
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.told(&a, Reported::Doing(Doing::Idle));
    assert_eq!(utsikt.now(), works(0, 0), "what it runs goes on");
    utsikt.tick(30);
    utsikt.used(2_100);
    assert_eq!(utsikt.now(), idle("14:00"));
    utsikt.told(&a, Reported::Doing(Doing::Working));
    utsikt.tick(60);
    utsikt.used(2_100);
    assert_eq!(utsikt.now(), works(1, 0), "thinking uses none");
}

fn works_outside(minutes: i64) -> RepoNow {
    RepoNow::Working {
        minutes,
        agents: 0,
        outside: true,
    }
}

#[test]
fn one_session_s_work_does_not_carry_over_to_another_s() {
    let utsikt = Sandboxed::new();
    utsikt.listed(&[("a", Doing::Working)]);
    utsikt.tick(111 * 60);
    utsikt.listed(&[("a", Doing::Working)]);
    assert_eq!(utsikt.now(), works_outside(111));
    utsikt.tick(60);
    utsikt.listed(&[("c", Doing::Working)]);
    assert_eq!(utsikt.now(), works_outside(0), "a ended as c began");
}

#[test]
fn work_goes_on_while_a_session_that_worked_works_on() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.told(&a, Reported::Doing(Doing::Working));
    utsikt.tick(5 * 60);
    utsikt.listed(&[("c", Doing::Working)]);
    assert_eq!(utsikt.now(), works(5, 0), "a works on, and c with it");
    utsikt.tick(5 * 60);
    utsikt.listed(&[("c", Doing::Working)]);
    utsikt.told(&a, Reported::Doing(Doing::Idle));
    assert_eq!(utsikt.now(), works_outside(10), "c worked all along");
}

#[test]
fn work_is_outside_ludwig_only_where_no_hook_and_no_start_of_ludwig_s_tells_of_it() {
    let utsikt = Sandboxed::new();
    utsikt.listed(&[("c", Doing::Working)]);
    utsikt.tick(30 * 60);
    utsikt.listed(&[("c", Doing::Working)]);
    assert_eq!(utsikt.now(), works_outside(30), "claude agents alone");
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.told(&a, Reported::Doing(Doing::Working));
    assert_eq!(utsikt.now(), works(30, 0), "and a session with hooks");
    utsikt.told(&a, Reported::Doing(Doing::Idle));
    utsikt.listed(&[]);
    assert_eq!(utsikt.now(), idle("14:30"));
    utsikt.tick(20 * 60);
    utsikt.used(2_000);
    utsikt.tick(2);
    utsikt.used(4_000);
    assert_eq!(utsikt.now(), works(0, 0), "what Ludwig's run runs");
}

#[test]
fn an_idle_session_with_subagents_works_inside_ludwig() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.told(&a, agent("x", true));
    utsikt.told(&a, Reported::Doing(Doing::Idle));
    assert_eq!(utsikt.now(), works(0, 1));
}

#[test]
fn a_stopped_session_s_work_does_not_carry_over_to_one_opened_by_hand() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.told(&a, Reported::Doing(Doing::Working));
    utsikt.tick(111 * 60);
    utsikt.hub.refresh();
    assert_eq!(utsikt.now(), works(111, 0));
    let run = utsikt.hub.run_of(&name("utsikt")).unwrap();
    let Run::Running { id, .. } = run else {
        panic!("{run:?}");
    };
    utsikt.hub.stop(&name("utsikt"), &id).unwrap();
    utsikt.listed(&[("c", Doing::Working)]);
    assert_eq!(utsikt.activity("a"), Activity::Ended);
    assert_eq!(utsikt.now(), works_outside(0));
}

#[test]
fn a_turn_that_ends_or_begins_while_its_run_works_keeps_the_since() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.told(&a, Reported::Doing(Doing::Working));
    utsikt.tick(5 * 60);
    utsikt.used(0);
    utsikt.tick(2);
    utsikt.used(2_000);
    utsikt.told(&a, Reported::Doing(Doing::Idle));
    assert_eq!(
        utsikt.now(),
        works(5, 0),
        "the turn ended, the run works on"
    );
    utsikt.tick(60);
    utsikt.told(&a, Reported::Doing(Doing::Working));
    utsikt.hub.refresh();
    assert_eq!(utsikt.now(), works(6, 0), "a new turn, the processor quiet");
}

#[test]
fn a_subagent_whose_end_was_lost_is_forgotten_after_half_an_hour_unheard_and_idle() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.used(0);
    utsikt.told(&a, Reported::Doing(Doing::Idle));
    utsikt.told(&a, agent("x", true));
    utsikt.tick(20 * 60);
    utsikt.used(0);
    assert_eq!(utsikt.now(), works(20, 1));
    utsikt.told(&a, agent("x", true));
    utsikt.tick(29 * 60);
    utsikt.used(0);
    assert_eq!(
        utsikt.now(),
        works(49, 1),
        "a report of it came 29 minutes ago"
    );
    let mut cpu = 0;
    for _ in 0..6 {
        utsikt.tick(20);
        cpu += 5_000;
        utsikt.used(cpu);
    }
    assert_eq!(
        utsikt.now(),
        works(51, 1),
        "unheard for 31 minutes, but its run is busy"
    );
    utsikt.tick(31);
    utsikt.used(cpu);
    assert_eq!(utsikt.now(), idle("14:51"), "and now not busy");
    utsikt.told(&a, agent("x", false));
    utsikt.told(&a, agent("y", true));
    assert_eq!(utsikt.now(), works(0, 1), "a new one counts");
}

#[test]
fn an_agent_id_is_short_and_printable_and_a_repo_has_only_so_many_sessions() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    let id = |id: &str| utsikt.hub.told(&a, agent(id, true), 1, None);
    for bad in [
        "",
        "a b",
        "a\nb",
        "a\u{202e}b",
        &"x".repeat(65),
        &"ä".repeat(33),
    ] {
        assert!(
            matches!(id(bad), Err(HubError::Doing(DoingError::BadAgentId))),
            "{bad:?}"
        );
    }
    assert!(id(&"x".repeat(64)).is_ok());
    assert_eq!(utsikt.now(), works(0, 1), "only the one that fits counts");

    for n in 1..sessions::MOST_TOLD {
        let other = utsikt.proven(&format!("s{n}"));
        utsikt.told(&other, Reported::Doing(Doing::Idle));
    }
    let one_more = utsikt.proven("one more");
    let refused = utsikt
        .hub
        .told(&one_more, Reported::Doing(Doing::Working), 1, None);
    assert!(matches!(
        refused,
        Err(HubError::Doing(DoingError::TooManySessions(32)))
    ));
    utsikt.told(&a, Reported::Doing(Doing::Working));
    assert_eq!(
        utsikt.activity("a"),
        runs(Doing::Working),
        "one it knows goes on"
    );
}

#[test]
fn a_subagent_s_report_after_a_prompt_says_the_prompt_was_answered() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    utsikt.told(&a, agent("x", true));
    utsikt.told(&a, Reported::Doing(waiting("Allow Bash?")));
    utsikt.tick(60);
    utsikt.told(&a, agent("x", true));
    assert_eq!(utsikt.activity("a"), runs(Doing::Working));
    assert_eq!(utsikt.now(), works(0, 1));
    utsikt.told(&a, Reported::Doing(waiting("Allow Bash?")));
    utsikt.told(&a, agent("x", false));
    assert_eq!(utsikt.now(), works(0, 0), "an end too");
}

#[test]
fn a_gap_in_the_reports_forgets_the_subagents() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    utsikt.hub.arrive(&a).unwrap();
    let tell = |reported, sequence| utsikt.hub.told(&a, reported, sequence, None).unwrap();
    tell(Reported::Doing(Doing::Idle), 1);
    tell(agent("x", true), 2);
    tell(agent("y", true), 3);
    tell(agent("y", true), 3);
    assert_eq!(utsikt.now(), works(0, 2), "one sent twice is no gap");
    tell(agent("z", true), 6);
    assert_eq!(
        utsikt.now(),
        works(0, 1),
        "x and y may have ended in 4 and 5"
    );
}

#[test]
fn a_session_whose_hooks_report_hears_whether_its_repo_listens() {
    let utsikt = Sandboxed::new();
    let a = utsikt.proven("a");
    let unknown = utsikt.hub.listening(&a).unwrap_err().to_string();
    assert!(unknown.starts_with("Ludwig can't tell"), "{unknown}");
    utsikt.told(&a, Reported::Started);
    assert!(!utsikt.hub.listening(&a).unwrap());
    utsikt.hub.next_message(&a);
    utsikt.tick(4);
    assert!(
        utsikt.hub.listening(&a).unwrap(),
        "an inbox calls each second"
    );
    utsikt.tick(2);
    assert!(
        !utsikt.hub.listening(&a).unwrap(),
        "it called 6 seconds ago"
    );
    let shared = utsikt.session("a", &Door::Shared);
    let shared = utsikt.hub.listening(&shared).unwrap_err().to_string();
    assert!(shared.contains("own door"), "{shared}");
    let run = utsikt.hub.run_of(&name("utsikt")).unwrap();
    let Run::Running { id, .. } = run else {
        panic!("{run:?}");
    };
    utsikt.hub.stop(&name("utsikt"), &id).unwrap();
    assert!(
        utsikt.hub.listening(&a).is_err(),
        "a session of a run that ended"
    );
}
