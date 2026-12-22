//! The decks and cards, and handing an issue over: in memory, with a clock that the tests
//! move.

use super::*;
use ::sessions::{Doing, Listed, MemorySessions};
use fact_log::MemoryLog;
use file_store::MemoryStorage;
use issue::MemoryFiles;
use repos::{Bytes, Repo};
use runner::{MemoryUnits, Why};

fn start() -> DateTime<Utc> {
    "2026-12-21T11:03:00Z".parse().unwrap()
}

fn name(name: &str) -> RepoName {
    name.parse().unwrap()
}

fn number(n: &str) -> IssueNumber {
    n.parse().unwrap()
}

/// A hub that manages ludwig, whose issues are #10 (open), #11 (doing) and #12 (done).
struct Overview {
    hub: Hub,
    units: MemoryUnits,
    sessions: MemorySessions,
    issues: MemoryFiles,
    log: MemoryLog,
    clock: Arc<Mutex<DateTime<Utc>>>,
}

impl Overview {
    fn new() -> Self {
        let clock = Arc::new(Mutex::new(start()));
        let read = clock.clone();
        let now = move || *read.lock().unwrap();
        let units = MemoryUnits::new(now.clone());
        let ludwig = Repo {
            name: name("ludwig"),
            dir: "/projects/ludwig".into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: None,
        };
        let sessions = MemorySessions::default();
        let watch = Watch::new(sessions.clone(), |dir| {
            let name = dir.file_name().and_then(|name| name.to_str());
            Ok(name.map(|name| name.parse().unwrap()))
        });
        let issues = MemoryFiles::default();
        issues.put(
            "/projects/ludwig/issues",
            &[
                ("0010-a.md", "---\nstatus: open\n---\n# Start sessions\n"),
                ("0011-b.md", "---\nstatus: doing\n---\n# Hooks\n"),
                ("0012-c.md", "---\nstatus: done\n---\n# Bus\n"),
            ],
        );
        let log = MemoryLog::default();
        let hub = Hub::open(
            log.clone(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(vec![ludwig], units.clone()),
            watch,
            issues.clone(),
            vec![],
        )
        .unwrap();
        hub.refresh_issues();
        Self {
            hub,
            units,
            sessions,
            issues,
            log,
            clock,
        }
    }

    fn tick(&self, seconds: i64) {
        *self.clock.lock().unwrap() += TimeDelta::seconds(seconds);
    }

    /// Claude Code lists these sessions, of ludwig unless they say otherwise.
    fn listed(&self, sessions: &[(&str, &str, Option<Doing>)]) {
        let sessions = sessions
            .iter()
            .map(|(id, repo, doing)| ::sessions::Session {
                id: id.parse().unwrap(),
                dir: format!("/projects/{repo}").into(),
                doing: doing.clone(),
            });
        let sessions = sessions.collect();
        self.sessions.now_run(Listed {
            sessions,
            unreadable: 0,
        });
        self.hub.refresh_sessions();
    }

    fn deck(&self) -> Deck {
        let view = self.hub.subscribe().unwrap().borrow().clone();
        view.decks[0].clone()
    }

    fn cards(&self) -> Vec<Card> {
        match self.deck().issues {
            Issues::Read { cards } => cards,
            other => panic!("{other:?}"),
        }
    }

    fn stage(&self, n: &str) -> Stage {
        let cards = self.cards().into_iter();
        let card = cards.into_iter().find(|card| card.number == number(n));
        card.unwrap().stage
    }

    /// A session of ludwig, through its own door.
    fn door(&self, id: &str) -> Speaker {
        let claim = Sender {
            id: id.parse().unwrap(),
            dir: "/projects/ludwig".into(),
            repo: name("ludwig"),
        };
        self.hub.admit(&Door::Of(name("ludwig")), claim).unwrap()
    }

    fn work_on(&self, n: &str) -> Result<(), HubError> {
        self.hub.work_on(&name("ludwig"), number(n))
    }

    fn messages(&self) -> Vec<bus::view::Message> {
        self.hub.subscribe().unwrap().borrow().bus.messages.clone()
    }
}

fn doing(session: Presence) -> Stage {
    Stage::Doing { session }
}

#[test]
fn a_card_for_each_issue_that_isnt_done() {
    let overview = Overview::new();
    let titles: Vec<_> = overview.cards().into_iter().map(|c| c.title).collect();
    assert_eq!(titles, ["Hooks", "Start sessions"]);
    assert_eq!(overview.stage("10"), Stage::Next);
}

#[test]
fn cards_go_by_stage_doing_handed_next_then_by_number() {
    let overview = Overview::new();
    overview.issues.put(
        "/projects/ludwig/issues",
        &[
            ("0001-a.md", "---\nstatus: open\n---\n# One\n"),
            ("0002-b.md", "---\nstatus: open\n---\n# Two\n"),
            ("0003-c.md", "---\nstatus: doing\n---\n# Three\n"),
            ("0004-d.md", "---\nstatus: open\n---\n# Four\n"),
            ("0005-e.md", "---\nstatus: doing\n---\n# Five\n"),
            ("0006-f.md", "---\nstatus: open\n---\n# Six\n"),
        ],
    );
    overview.hub.refresh_issues();
    overview.listed(&[]);
    overview.work_on("6").unwrap();
    overview.work_on("4").unwrap();
    let numbers: Vec<_> = overview.cards().into_iter().map(|c| c.number).collect();
    let expected: Vec<_> = ["3", "5", "4", "6", "1", "2"].map(number).into();
    assert_eq!(numbers, expected);
}

#[test]
fn whether_a_session_works_on_it_is_told_from_the_run_or_from_claude_code() {
    let overview = Overview::new();
    assert_eq!(
        overview.stage("11"),
        doing(Presence::Unknown),
        "nobody looked"
    );
    overview.listed(&[]);
    assert_eq!(overview.stage("11"), doing(Presence::None));
    overview.listed(&[("a", "ludwig", Some(Doing::Idle))]);
    assert_eq!(
        overview.stage("11"),
        doing(Presence::Runs),
        "by Claude Code alone"
    );
    overview.listed(&[("a", "ludwig", None)]);
    assert_eq!(
        overview.stage("11"),
        doing(Presence::Unknown),
        "it can't tell"
    );
    overview.listed(&[("a", "utsikt", Some(Doing::Idle))]);
    assert_eq!(
        overview.stage("11"),
        doing(Presence::None),
        "another repo's"
    );

    overview
        .hub
        .start(&name("ludwig"), Conversation::New)
        .unwrap();
    assert_eq!(overview.stage("11"), doing(Presence::Runs), "by the unit");
    assert_eq!(overview.deck().session, Presence::Runs);
}

#[test]
fn work_on_an_issue_writes_to_its_repo_and_starts_its_session_once() {
    let overview = Overview::new();
    overview.listed(&[]);
    overview.work_on("10").unwrap();
    let messages = overview.messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].text, "work on #10 (Start sessions)");
    assert_eq!(
        (messages[0].from.clone(), messages[0].issue),
        (None, Some(number("10")))
    );
    assert_eq!(
        overview.units.started(),
        [(name("ludwig"), Conversation::New)]
    );
    let handed = Stage::Handed {
        message: messages[0].id,
        taken: false,
    };
    assert_eq!(overview.stage("10"), handed);

    assert!(matches!(
        overview.work_on("10"),
        Err(HubError::Work(WorkError::Handed { .. }))
    ));
    assert_eq!(overview.messages().len(), 1);
    assert_eq!(overview.units.started().len(), 1);

    let session = overview.door("a");
    overview.hub.take(&session, messages[0].id).unwrap();
    let taken = Stage::Handed {
        message: messages[0].id,
        taken: true,
    };
    assert_eq!(overview.stage("10"), taken);
    let reply = overview
        .hub
        .reply_from(&session, messages[0].id, "On it".into());
    reply.unwrap();
    assert_eq!(
        overview.stage("10"),
        Stage::Next,
        "until the file says doing"
    );
}

#[test]
fn a_session_that_runs_gets_the_message_and_nothing_is_started() {
    let overview = Overview::new();
    overview.listed(&[("a", "ludwig", Some(Doing::Working))]);
    overview.work_on("10").unwrap();
    assert_eq!(overview.messages().len(), 1);
    assert_eq!(overview.units.started(), []);
}

#[test]
fn a_running_unit_is_a_session_without_a_look_at_claude_code() {
    let overview = Overview::new();
    overview
        .hub
        .start(&name("ludwig"), Conversation::New)
        .unwrap();
    assert_eq!(overview.deck().session, Presence::Runs);
    overview.work_on("10").unwrap();
    assert_eq!(overview.messages().len(), 1);
    assert_eq!(overview.units.started().len(), 1, "only the first start");
}

#[test]
fn nothing_is_handed_over_while_it_cant_be_told_whether_a_session_runs() {
    let overview = Overview::new();
    for listed in [None, Some(None)] {
        if let Some(doing) = listed {
            overview.listed(&[("a", "ludwig", doing)]);
        }
        assert!(matches!(
            overview.work_on("10"),
            Err(HubError::Work(WorkError::CannotTell(_)))
        ));
    }
    assert_eq!(overview.log.read().unwrap(), []);
    assert_eq!(overview.units.started(), []);
}

#[test]
fn only_an_open_issue_of_a_listed_repo_is_handed_over() {
    let overview = Overview::new();
    overview.listed(&[]);
    for n in ["11", "12"] {
        assert!(
            matches!(
                overview.work_on(n),
                Err(HubError::Work(WorkError::NotOpen { .. }))
            ),
            "{n}"
        );
    }
    assert!(matches!(
        overview.work_on("13"),
        Err(HubError::Work(WorkError::UnknownIssue { .. }))
    ));
    let other = overview.hub.work_on(&name("mdma"), number("10"));
    assert!(matches!(
        other,
        Err(HubError::Work(WorkError::NotListed(_)))
    ));
    assert_eq!(overview.log.read().unwrap(), []);
}

#[test]
fn a_failed_start_is_an_error_and_the_message_waits() {
    let overview = Overview::new();
    overview.listed(&[]);
    overview.units.fail(Some(UnitsError("no systemd".into())));
    let failed = overview.work_on("10");
    assert!(matches!(
        failed,
        Err(HubError::Runner(RunnerError::Units(_)))
    ));
    let message = overview.messages()[0].id;
    let handed = Stage::Handed {
        message,
        taken: false,
    };
    assert_eq!(overview.stage("10"), handed);
}

#[test]
fn a_start_that_finds_the_session_running_already_is_no_failure() {
    let overview = Overview::new();
    overview.listed(&[]);
    assert_eq!(overview.deck().session, Presence::None);
    // Another click started it since the last look.
    let running = Run::Running {
        id: RunId("run-0".into()),
        since: start(),
        usage: runner::Usage::default(),
        dir: "/projects/ludwig".into(),
        limit: Bytes::gb(8),
        isolated: true,
    };
    overview.units.becomes(&name("ludwig"), running);
    overview.work_on("10").unwrap();
    assert_eq!(overview.messages().len(), 1);
    assert_eq!(overview.units.started(), []);
}

#[test]
fn a_bad_file_hides_the_cards_and_is_named() {
    let overview = Overview::new();
    overview.issues.put(
        "/projects/ludwig/issues",
        &[
            ("0010-a.md", "---\nstatus: open\n---\n# Start sessions\n"),
            ("0011-b.md", ""),
        ],
    );
    overview.hub.refresh_issues();
    let problem = "issues/0011-b.md: missing front matter between `---` lines".into();
    assert_eq!(overview.deck().issues, Issues::Bad { problem });
    overview.listed(&[]);
    assert!(matches!(
        overview.work_on("10"),
        Err(HubError::Work(WorkError::UnknownIssue { .. }))
    ));
}

#[test]
fn issues_are_shown_only_from_a_recent_look() {
    let overview = Overview::new();
    overview.tick(11);
    assert_eq!(overview.deck().issues, Issues::Unread);
    overview.hub.refresh_issues();
    assert_eq!(overview.cards().len(), 2);
    overview.hub.give_up_refresh_issues();
    let problem = "issues: the look takes too long".into();
    assert_eq!(overview.deck().issues, Issues::Bad { problem });
}

#[test]
fn a_repo_off_the_list_has_a_deck_once_it_is_heard_from() {
    let overview = Overview::new();
    let claim = Sender {
        id: "m".parse().unwrap(),
        dir: "/projects/mdma".into(),
        repo: name("mdma"),
    };
    let mdma = overview.hub.admit(&Door::Shared, claim).unwrap();
    overview.hub.arrive(&mdma).unwrap();
    let view = overview.hub.subscribe().unwrap().borrow().clone();
    let decks: Vec<_> = view.decks.iter().map(|d| d.repo.to_string()).collect();
    assert_eq!(decks, ["ludwig", "mdma"]);
    let why = "not on the list".into();
    assert_eq!(view.decks[1].issues, Issues::None { why });
}

#[test]
fn an_isolated_session_that_claude_code_cant_see_has_not_ended() {
    let overview = Overview::new();
    overview
        .hub
        .start(&name("ludwig"), Conversation::New)
        .unwrap();
    overview.hub.arrive(&overview.door("a")).unwrap();
    overview.tick(1);
    overview.listed(&[]);
    let view = overview.hub.subscribe().unwrap().borrow().clone();
    let shown = Activity::Unknown { ran: true };
    assert_eq!(view.bus.sessions[0].activity, shown);
    assert_eq!(view.decks[0].session, Presence::Runs);

    let Run::Running { id, .. } = overview.hub.run_of(&name("ludwig")).unwrap() else {
        panic!("it doesn't run");
    };
    overview.hub.stop(&name("ludwig"), &id).unwrap();
    overview.listed(&[]);
    let view = overview.hub.subscribe().unwrap().borrow().clone();
    assert_eq!(view.bus.sessions[0].activity, Activity::Ended);
    assert_eq!(view.decks[0].session, Presence::None);
}

#[test]
fn a_session_heard_from_before_the_isolated_run_started_has_ended() {
    let overview = Overview::new();
    overview.hub.arrive(&overview.door("a")).unwrap();
    overview.tick(1);
    overview
        .hub
        .start(&name("ludwig"), Conversation::New)
        .unwrap();
    overview.tick(1);
    overview.listed(&[]);
    let view = overview.hub.subscribe().unwrap().borrow().clone();
    assert_eq!(view.bus.sessions[0].activity, Activity::Ended);
    assert_eq!(view.decks[0].session, Presence::Runs, "by the unit");
}

#[test]
fn nothing_is_told_from_a_run_that_was_found_before_a_failed_look() {
    let overview = Overview::new();
    overview
        .hub
        .start(&name("ludwig"), Conversation::New)
        .unwrap();
    overview.hub.arrive(&overview.door("a")).unwrap();
    overview.tick(1);
    overview.listed(&[]);
    assert_eq!(overview.deck().session, Presence::Runs);

    let broken = UnitsError("systemd is gone".into());
    overview.units.hide(&name("ludwig"), Some(broken));
    overview.hub.refresh();
    overview.listed(&[]);
    let view = overview.hub.subscribe().unwrap().borrow().clone();
    assert!(view.managed[0].stale);
    assert_eq!(view.decks[0].session, Presence::Unknown);
    assert_eq!(overview.stage("11"), doing(Presence::Unknown));
    let shown = Activity::Unknown { ran: false };
    assert_eq!(
        view.bus.sessions[0].activity, shown,
        "neither runs nor ended"
    );
    assert!(matches!(
        overview.work_on("10"),
        Err(HubError::Work(WorkError::CannotTell(_)))
    ));
    assert_eq!(overview.messages(), []);
    overview.listed(&[("b", "ludwig", Some(Doing::Idle))]);
    assert_eq!(
        overview.deck().session,
        Presence::Runs,
        "Claude Code sees one"
    );

    overview.units.hide(&name("ludwig"), None);
    overview.hub.refresh();
    assert_eq!(overview.deck().session, Presence::Runs, "seen again");
}

#[test]
fn a_repo_listens_while_a_session_of_it_waits_for_its_next_message() {
    let overview = Overview::new();
    assert!(!overview.deck().listening);
    overview.hub.next_message(&overview.door("a"));
    assert!(overview.deck().listening);
    overview.tick(6);
    assert!(!overview.deck().listening, "the polls stopped");
}

#[test]
fn a_repo_asks_while_a_session_of_it_waits_for_the_answer() {
    let overview = Overview::new();
    let session = overview.door("a");
    let question = overview.hub.ask(&session, Ask::new(None, "?"), vec![]);
    let question = question.unwrap();
    let to_repo = Some(name("utsikt"));
    let other = overview.hub.ask(&session, Ask::new(to_repo, "?"), vec![]);
    let other = other.unwrap();
    assert_eq!(overview.deck().asking, []);
    for item in [question, other] {
        overview.hub.answer_to(&session, item).unwrap();
    }
    assert_eq!(overview.deck().asking, [question, other]);
    overview.hub.reply(question, "Yes".into()).unwrap();
    assert_eq!(overview.deck().asking, [other], "answered");
    overview.tick(6);
    assert_eq!(overview.deck().asking, [], "the polls stopped");
}

#[test]
fn what_runs_and_who_waits_are_no_facts() {
    let overview = Overview::new();
    let session = overview.door("a");
    overview.hub.next_message(&session);
    overview.hub.refresh_issues();
    assert_eq!(overview.log.read().unwrap(), []);
}

impl Overview {
    fn blocked_cards(&self) -> Vec<(IssueNumber, Option<String>)> {
        let cards = self.cards().into_iter();
        cards.map(|card| (card.number, card.blocked)).collect()
    }
}

#[test]
fn a_block_shows_on_the_deck_and_on_the_card_of_its_issue_until_it_ends() {
    let overview = Overview::new();
    let ludwig = overview.door("session-a");
    let reason = "Can't push: the auto mode check denies it";
    let hub = &overview.hub;
    hub.blocked(&ludwig, reason.into(), Some(number("11")))
        .unwrap();
    let shown = Some(Blocked {
        reason: reason.into(),
        at: "21 Dec 11:03".into(),
        issue: Some(number("11")),
        proven: true,
    });
    assert_eq!(overview.deck().blocked, shown);
    let cards = vec![(number("11"), Some(reason.into())), (number("10"), None)];
    assert_eq!(overview.blocked_cards(), cards);
    assert_eq!(hub.next_message(&ludwig), None, "the coordinator's own");

    assert!(hub.unblocked(&ludwig, None).unwrap());
    assert_eq!(overview.deck().blocked, None);
    assert_eq!(overview.blocked_cards()[0], (number("11"), None));

    overview.tick(60);
    hub.refresh_issues();
    hub.blocked(&ludwig, "No network".into(), None).unwrap();
    let blocked = overview.deck().blocked.unwrap();
    assert_eq!((blocked.at.as_str(), blocked.issue), ("21 Dec 11:04", None));
    assert!(overview.blocked_cards().iter().all(|(_, b)| b.is_none()));
    hub.say(&ludwig, None, "Going on".into(), None).unwrap();
    assert_eq!(overview.deck().blocked, None, "a status ends it");
}

#[test]
fn the_coordinator_hears_of_a_block_at_once() {
    let overview = Overview::new();
    let claim = Sender {
        id: "session-m".parse().unwrap(),
        dir: "/projects/mdma".into(),
        repo: name("mdma"),
    };
    let mdma = overview.hub.admit(&Door::Shared, claim).unwrap();
    let hub = &overview.hub;
    hub.blocked(&mdma, "Stuck on a prompt".into(), Some(number("4")))
        .unwrap();
    let view = hub.subscribe().unwrap().borrow().clone();
    let deck = view.decks.iter().find(|deck| deck.repo == name("mdma"));
    let blocked = deck.unwrap().blocked.clone().unwrap();
    assert_eq!(blocked.reason, "Stuck on a prompt");
    assert!(!blocked.proven, "through the shared socket");

    let told = hub.next_message(&overview.door("session-a")).unwrap();
    assert_eq!(told.from, Some(name("mdma")));
    assert_eq!(told.text, "blocked on #4: Stuck on a prompt");
}

#[test]
fn a_block_ends_with_the_run_of_the_session_that_said_it() {
    let overview = Overview::new();
    let hub = &overview.hub;
    let ludwig = name("ludwig");
    let runs = || match hub.run_of(&ludwig).unwrap() {
        Run::Running { id, .. } => id,
        other => panic!("{other:?}"),
    };
    hub.start(&ludwig, Conversation::New).unwrap();
    overview.tick(60);
    hub.blocked(&overview.door("a"), "Stuck".into(), None)
        .unwrap();
    hub.refresh();
    assert!(overview.deck().blocked.is_some());
    overview.tick(1);
    hub.stop(&ludwig, &runs()).unwrap();
    assert_eq!(overview.deck().blocked, None, "stopped");

    overview.tick(60);
    hub.start(&ludwig, Conversation::New).unwrap();
    overview.tick(60);
    hub.blocked(&overview.door("b"), "Stuck".into(), None)
        .unwrap();
    let failed = Run::Failed {
        at: None,
        why: Why::Lost,
    };
    overview.units.becomes(&ludwig, failed);
    overview.tick(1);
    hub.refresh();
    assert_eq!(overview.deck().blocked, None, "failed");

    // A session that Ludwig didn't start, after the run ended.
    overview.tick(60);
    hub.blocked(&overview.door("c"), "Stuck".into(), None)
        .unwrap();
    hub.refresh();
    assert!(overview.deck().blocked.is_some(), "opened by hand");
    overview.tick(60);
    hub.start(&ludwig, Conversation::New).unwrap();
    assert_eq!(overview.deck().blocked, None, "a later run");
}

#[test]
fn going_on_says_whether_a_block_ended() {
    let overview = Overview::new();
    let hub = &overview.hub;
    let a = overview.door("a");
    let wrong = Some(number("12"));
    assert!(!hub.unblocked(&a, wrong).unwrap(), "nothing to refuse");
    assert_eq!(overview.log.read().unwrap(), [], "nothing to record");

    hub.blocked(&a, "Stuck".into(), Some(number("11"))).unwrap();
    let refused = hub.unblocked(&a, wrong).unwrap_err();
    assert!(matches!(
        refused,
        HubError::Refused(Refusal::NotBlockedOn { .. })
    ));
    assert!(hub.unblocked(&a, Some(number("11"))).unwrap());
    assert!(!hub.unblocked(&a, None).unwrap());

    // A block whose run ended is none.
    let ludwig = name("ludwig");
    hub.start(&ludwig, Conversation::New).unwrap();
    overview.tick(60);
    hub.blocked(&a, "Stuck".into(), Some(number("11"))).unwrap();
    overview.tick(1);
    let Run::Running { id, .. } = hub.run_of(&ludwig).unwrap() else {
        panic!("it doesn't run");
    };
    hub.stop(&ludwig, &id).unwrap();
    assert!(!hub.unblocked(&a, wrong).unwrap(), "its run ended");
}
