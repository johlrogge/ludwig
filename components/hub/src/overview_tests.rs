//! The decks and cards, and handing an issue over: in memory, with a clock that the tests
//! move.

use super::*;
use crate::{HeldUp, Need, NeedState};
use ::sessions::{Doing, Listed, MemorySessions};
use fact_log::MemoryLog;
use file_store::MemoryStorage;
use issue::MemoryFiles;
use repos::{Bytes, Repo};
use runner::{MemoryUnits, Why};

fn start() -> DateTime<Utc> {
    "2026-12-21T11:03:00Z".parse().unwrap()
}

pub(super) fn name(name: &str) -> RepoName {
    name.parse().unwrap()
}

pub(super) fn number(n: &str) -> IssueNumber {
    n.parse().unwrap()
}

/// A hub that manages ludwig, whose issues are #10 (open), #11 (doing) and #12 (done).
pub(super) struct Overview {
    pub(super) hub: Hub,
    pub(super) units: MemoryUnits,
    sessions: MemorySessions,
    issues: MemoryFiles,
    goals: goals::MemoryFiles,
    roadmap: roadmap::MemoryFiles,
    pub(super) log: MemoryLog,
    clock: Arc<Mutex<DateTime<Utc>>>,
}

impl Overview {
    pub(super) fn new() -> Self {
        Self::listing(&["ludwig"])
    }

    /// The same, listing these repos too, in this order; ludwig must be the first.
    fn listing(listed: &[&str]) -> Self {
        let clock = Arc::new(Mutex::new(start()));
        let read = clock.clone();
        let now = move || *read.lock().unwrap();
        let units = MemoryUnits::new(now.clone());
        let repos = listed.iter().map(|repo| Repo {
            name: name(repo),
            dir: format!("/projects/{repo}").into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color: None,
            commands: Default::default(),
        });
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
        let goals = goals::MemoryFiles::default();
        let roadmap = roadmap::MemoryFiles::default();
        let log = MemoryLog::default();
        let hub = Hub::open(
            log.clone(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(repos.collect(), units.clone()),
            watch,
            crate::Files::memory(issues.clone())
                .with_goals(goals.clone())
                .with_roadmap(roadmap.clone()),
            crate::Stores::in_memory(),
            vec![],
        )
        .unwrap();
        hub.refresh_issues();
        Self {
            hub,
            units,
            sessions,
            issues,
            goals,
            roadmap,
            log,
            clock,
        }
    }

    pub(super) fn tick(&self, seconds: i64) {
        *self.clock.lock().unwrap() += TimeDelta::seconds(seconds);
    }

    /// Claude Code lists these sessions, of ludwig unless they say otherwise.
    pub(super) fn listed(&self, sessions: &[(&str, &str, Option<Doing>)]) {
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

    pub(super) fn deck(&self) -> Deck {
        let view = self.hub.subscribe().unwrap().borrow().clone();
        view.decks[0].clone()
    }

    pub(super) fn cards(&self) -> Vec<Card> {
        self.cards_of("ludwig")
    }

    fn cards_of(&self, repo: &str) -> Vec<Card> {
        let view = self.hub.subscribe().unwrap().borrow().clone();
        let deck = view.decks.iter().find(|deck| deck.repo == name(repo));
        match deck.unwrap().issues.clone() {
            Issues::Read { cards } => cards,
            other => panic!("{other:?}"),
        }
    }

    pub(super) fn stage(&self, n: &str) -> Stage {
        self.card("ludwig", n).stage
    }

    pub(super) fn card(&self, repo: &str, n: &str) -> Card {
        let cards = self.cards_of(repo).into_iter();
        let card = cards.into_iter().find(|card| card.number == number(n));
        card.unwrap()
    }

    /// The repo's issues are these, as `(file name, status, needs, title)`, and were looked at.
    pub(super) fn put(&self, repo: &str, issues: &[(&str, &str, &str, &str)]) {
        let texts: Vec<_> = issues
            .iter()
            .map(|(file, status, needs, title)| {
                let needs = if needs.is_empty() {
                    String::new()
                } else {
                    format!("needs: {needs}\n")
                };
                (
                    *file,
                    format!("---\nstatus: {status}\n{needs}---\n# {title}\n"),
                )
            })
            .collect();
        let files: Vec<_> = texts.iter().map(|(f, t)| (*f, t.as_str())).collect();
        self.issues.put(format!("/projects/{repo}/issues"), &files);
        self.hub.refresh_issues();
    }

    /// A session of ludwig, through its own door.
    pub(super) fn door(&self, id: &str) -> Speaker {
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

/// Marked as doing, and named by no session.
fn doing(session: Presence) -> Stage {
    Stage::Doing {
        session,
        stale: true,
    }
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
        .reply_from(&session, messages[0].id, "On it".into(), None);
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

const GOALS: &str = concat!(
    r#"{"type":"header","format":"mikado-test goals","version":1,"source":"7c9a"}"#,
    "\n",
    r#"{"type":"goal","name":"spec::Hooks","title":"Hooks","rank":1,"parents":[],"subgoals":[],"state":"open","open":1,"failing":[],"prose":"","next":[]}"#,
    "\n",
);

#[test]
fn goals_are_read_in_the_look_at_the_issues_and_marked_by_the_issue_being_done() {
    let overview = Overview::new();
    let none = Goals::None {
        why: "no goals file".into(),
    };
    assert_eq!(overview.deck().goals, none);
    overview
        .goals
        .put("/projects/ludwig", &[("spec.goals", GOALS)]);
    let doing = "---\nstatus: doing\ngoal: spec::Hooks\n---\n# Hooks\n";
    overview
        .issues
        .put("/projects/ludwig/issues", &[("0011-b.md", doing)]);
    overview.hub.refresh_issues();
    let Goals::Read {
        fresh,
        done,
        total,
        open,
        cut,
        marked,
    } = overview.deck().goals
    else {
        panic!("not read");
    };
    let why = "no record (tests/spec.goals)".into();
    assert_eq!(fresh, Freshness::NotFresh { why });
    let marked_first = matches!(&open[0], GoalNode::Goal(shown) if shown.marked);
    assert_eq!(
        (done, total, open.len(), marked_first, cut),
        (0, 1, 1, true, None)
    );
    let name = "spec::Hooks".into();
    let title = "Hooks".into();
    assert_eq!(marked, Some(Marked::Known { name, title }));
}

#[test]
fn the_roadmap_is_read_in_the_look_at_the_issues_with_the_stages_of_their_cards() {
    let overview = Overview::new();
    let none = Roadmap::None {
        why: "no roadmap".into(),
    };
    assert_eq!(overview.deck().roadmap, none);
    let plan = "# Plan\n\n## Start sessions {#start}\n\n## Hooks {#hooks}\n";
    overview.roadmap.put("/projects/ludwig", plan);
    overview.put(
        "ludwig",
        &[
            ("0010-a.md", "open\nroadmap: start", "", "Start sessions"),
            ("0011-b.md", "doing\nroadmap: gone", "", "Hooks"),
            ("0012-c.md", "done\nroadmap: hooks", "", "Bus"),
            (
                "0013-d.md",
                "dropped\nwhy: stale\nroadmap: hooks",
                "",
                "Old",
            ),
            ("0014-e.md", "open", "[10]", "Loose"),
        ],
    );
    let staged = |n: &str, title: &str, stage: Stage| Staged {
        number: number(n),
        title: title.into(),
        stage,
    };
    let Roadmap::Read {
        sections,
        done,
        total,
        not_tied,
        unknown,
        untied,
        cut,
    } = overview.deck().roadmap
    else {
        panic!("not read");
    };
    let start = Section {
        key: "start".into(),
        title: "Start sessions".into(),
        done: 0,
        total: 1,
        dropped: 0,
        issues: vec![staged("10", "Start sessions", Stage::Next)],
    };
    let hooks = Section {
        key: "hooks".into(),
        title: "Hooks".into(),
        done: 1,
        total: 1,
        dropped: 1,
        issues: vec![],
    };
    assert_eq!(sections, [start, hooks]);
    assert_eq!((done, total, not_tied, cut), (1, 2, 2, None));
    let hooks = staged("11", "Hooks", overview.stage("11"));
    let gone = Misnamed {
        section: "gone".into(),
        issue: hooks,
    };
    assert_eq!(unknown, [gone]);
    assert_eq!(untied, [staged("14", "Loose", Stage::Waiting)]);

    overview.roadmap.put("/projects/ludwig", "## Start\n");
    overview.hub.refresh_issues();
    let Roadmap::Bad { problem } = overview.deck().roadmap else {
        panic!("read");
    };
    assert!(problem.starts_with("ROADMAP.md: line 1: "), "{problem}");
    overview.tick(11);
    assert_eq!(overview.deck().roadmap, Roadmap::Unread);
    overview.hub.give_up_refresh_issues();
    let problem = "roadmap: the look takes too long".into();
    assert_eq!(overview.deck().roadmap, Roadmap::Bad { problem });
}

#[test]
fn a_publish_between_looks_shows_the_goals_of_the_last_look() {
    let overview = Overview::new();
    overview
        .goals
        .put("/projects/ludwig", &[("spec.goals", GOALS)]);
    overview.hub.refresh_issues();
    let read = overview.deck().goals;
    assert!(matches!(read, Goals::Read { .. }), "{read:?}");
    overview
        .goals
        .put("/projects/ludwig", &[("spec.goals", "{}\n")]);
    overview.listed(&[]);
    assert_eq!(overview.deck().goals, read);
}

#[test]
fn goals_are_shown_only_from_a_recent_look() {
    let overview = Overview::new();
    overview.tick(11);
    assert_eq!(overview.deck().goals, Goals::Unread);
    overview.hub.give_up_refresh_issues();
    let problem = "goals: the look takes too long".into();
    assert_eq!(overview.deck().goals, Goals::Bad { problem });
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
    let colors: Vec<_> = view.decks.iter().map(|deck| deck.color).collect();
    assert_eq!(colors, [Some(palette::Color::Amber), None]);
    let sessions = view.bus.sessions.iter().map(|s| (s.name.as_str(), s.color));
    assert_eq!(sessions.collect::<Vec<_>>(), [("mdma", None)]);
}

#[test]
fn every_listed_repo_has_a_color_of_its_own_from_the_list() {
    let overview = Overview::listing(&["ludwig", "utsikt", "mdma"]);
    overview.hub.arrive(&overview.door("a")).unwrap();
    let view = overview.hub.subscribe().unwrap().borrow().clone();
    let colors: Vec<_> = view.decks.iter().map(|deck| deck.color).collect();
    use palette::Color::{Amber, Sky, Teal};
    assert_eq!(
        colors,
        [Some(Amber), Some(Teal), Some(Sky)],
        "as their names give"
    );
    assert_eq!(
        view.bus.sessions[0].color,
        Some(Amber),
        "a session of ludwig"
    );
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
    let question = overview
        .hub
        .ask(&session, Ask::new(None, "?"), vec![], None);
    let question = question.unwrap();
    let to_repo = Some(name("utsikt"));
    let other = overview
        .hub
        .ask(&session, Ask::new(to_repo, "?"), vec![], None);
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
        let reason = |blocked: Option<Blocked>| blocked.map(|blocked| blocked.reason);
        cards
            .map(|card| (card.number, reason(card.blocked)))
            .collect()
    }
}

#[test]
fn a_block_shows_on_the_deck_and_on_the_card_of_its_issue_until_it_ends() {
    let overview = Overview::new();
    let ludwig = overview.door("session-a");
    let reason = "Can't push: the auto mode check denies it";
    let hub = &overview.hub;
    hub.blocked(
        &ludwig,
        reason.into(),
        Some(number("11")),
        WaitsOn::Something,
        None,
    )
    .unwrap();
    let shown = Some(Blocked {
        reason: reason.into(),
        at: "21 Dec 11:03".into(),
        issue: Some(number("11")),
        proven: true,
        waits: Waits::Something,
    });
    assert_eq!(overview.deck().blocked, shown);
    let cards = vec![(number("11"), Some(reason.into())), (number("10"), None)];
    assert_eq!(overview.blocked_cards(), cards);
    assert_eq!(hub.next_message(&ludwig), None, "the coordinator's own");

    assert!(hub.unblocked(&ludwig, None, None).unwrap());
    assert_eq!(overview.deck().blocked, None);
    assert_eq!(overview.blocked_cards()[0], (number("11"), None));

    overview.tick(60);
    hub.refresh_issues();
    hub.blocked(&ludwig, "No network".into(), None, WaitsOn::Something, None)
        .unwrap();
    let blocked = overview.deck().blocked.unwrap();
    assert_eq!((blocked.at.as_str(), blocked.issue), ("21 Dec 11:04", None));
    assert!(overview.blocked_cards().iter().all(|(_, b)| b.is_none()));
    hub.say(&ludwig, None, "Going on".into(), None, None)
        .unwrap();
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
    hub.blocked(
        &mdma,
        "Stuck on a prompt".into(),
        Some(number("4")),
        WaitsOn::Something,
        None,
    )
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

impl Overview {
    fn mdma(&self) -> Speaker {
        let claim = Sender {
            id: "session-m".parse().unwrap(),
            dir: "/projects/mdma".into(),
            repo: name("mdma"),
        };
        self.hub.admit(&Door::Shared, claim).unwrap()
    }

    fn blocked_of(&self, repo: &str) -> Blocked {
        let view = self.hub.subscribe().unwrap().borrow().clone();
        let deck = view.decks.iter().find(|deck| deck.repo == name(repo));
        deck.unwrap().blocked.clone().unwrap()
    }
}

#[test]
fn a_block_on_the_operator_with_an_open_question_reaches_only_the_operator() {
    let overview = Overview::new();
    let (hub, mdma) = (&overview.hub, overview.mdma());
    let question = hub.ask(&mdma, Ask::new(None, "Which board?"), vec![], None);
    let question = question.unwrap();
    hub.blocked(&mdma, "Which board?".into(), None, WaitsOn::Operator, None)
        .unwrap();
    let coordinator = overview.door("session-a");
    assert_eq!(hub.next_message(&coordinator), None);
    let awaited = vec![bus::Awaited {
        id: question,
        kind: bus::AwaitedKind::Question,
    }];
    assert_eq!(overview.blocked_of("mdma").waits, Waits::Held { awaited });

    hub.reply(question, "The blue one".into()).unwrap();
    let blocked = overview.blocked_of("mdma");
    assert_eq!(blocked.waits, Waits::Answered, "until it goes on");
}

#[test]
fn a_block_on_a_question_put_off_reaches_the_coordinator() {
    let overview = Overview::new();
    let (hub, mdma) = (&overview.hub, overview.mdma());
    let question = hub.ask(&mdma, Ask::new(None, "Which board?"), vec![], None);
    let question = question.unwrap();
    hub.later(question, true).unwrap();
    hub.blocked(&mdma, "Which board?".into(), None, WaitsOn::Operator, None)
        .unwrap();
    let told = hub.next_message(&overview.door("session-a")).unwrap();
    assert_eq!(
        told.text,
        "blocked: Which board? (it waits on a question the operator put off)"
    );
    let awaited = vec![bus::Awaited {
        id: question,
        kind: bus::AwaitedKind::Question,
    }];
    assert_eq!(overview.blocked_of("mdma").waits, Waits::PutOff { awaited });
}

#[test]
fn the_card_of_a_blocks_issue_shows_the_block_as_its_deck_does() {
    let overview = Overview::new();
    let (hub, ludwig) = (&overview.hub, overview.door("session-a"));
    let ask = Ask::new(None, "Which way?");
    let question = hub.ask(&ludwig, ask, vec![], None).unwrap();
    let operator = WaitsOn::Operator;
    hub.blocked(
        &ludwig,
        "Which way?".into(),
        Some(number("11")),
        operator,
        None,
    )
    .unwrap();
    let shown = overview.deck().blocked;
    let awaited = vec![bus::Awaited {
        id: question,
        kind: bus::AwaitedKind::Question,
    }];
    assert_eq!(shown.clone().unwrap().waits, Waits::Held { awaited });
    let card = overview
        .cards()
        .into_iter()
        .find(|c| c.number == number("11"));
    assert_eq!(card.unwrap().blocked, shown);

    hub.reply(question, "Left".into()).unwrap();
    let shown = overview.deck().blocked;
    assert_eq!(shown.clone().unwrap().waits, Waits::Answered);
    let card = overview
        .cards()
        .into_iter()
        .find(|c| c.number == number("11"));
    assert_eq!(card.unwrap().blocked, shown);
}

#[test]
fn a_block_on_the_operator_without_an_open_question_reaches_the_coordinator() {
    let overview = Overview::new();
    let (hub, mdma) = (&overview.hub, overview.mdma());
    hub.blocked(&mdma, "Which board?".into(), None, WaitsOn::Operator, None)
        .unwrap();
    let told = hub.next_message(&overview.door("session-a")).unwrap();
    assert_eq!(told.from, Some(name("mdma")));
    assert_eq!(
        told.text,
        "blocked: Which board? (it says it waits for the operator, but has no open question \
         to them)"
    );
    assert_eq!(overview.blocked_of("mdma").waits, Waits::Unasked);
}

#[test]
fn a_block_on_a_repo_reaches_the_coordinator_naming_it() {
    let overview = Overview::new();
    let (hub, mdma) = (&overview.hub, overview.mdma());
    let utsikt = WaitsOn::Repo(name("utsikt"));
    hub.blocked(&mdma, "No h()".into(), None, utsikt, None)
        .unwrap();
    let told = hub.next_message(&overview.door("session-a")).unwrap();
    assert_eq!(
        told.text,
        "blocked: No h() (it waits for utsikt, but has no open question to it)"
    );
    let repo = name("utsikt");
    assert_eq!(overview.blocked_of("mdma").waits, Waits::Repo { repo });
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
    hub.blocked(
        &overview.door("a"),
        "Stuck".into(),
        None,
        WaitsOn::Something,
        None,
    )
    .unwrap();
    hub.refresh();
    assert!(overview.deck().blocked.is_some());
    overview.tick(1);
    hub.stop(&ludwig, &runs()).unwrap();
    assert_eq!(overview.deck().blocked, None, "stopped");

    overview.tick(60);
    hub.start(&ludwig, Conversation::New).unwrap();
    overview.tick(60);
    hub.blocked(
        &overview.door("b"),
        "Stuck".into(),
        None,
        WaitsOn::Something,
        None,
    )
    .unwrap();
    let failed = Run::Failed {
        at: None,
        why: Why::Lost,
        begun: None,
        last: runner::Last::default(),
    };
    overview.units.becomes(&ludwig, failed);
    overview.tick(1);
    hub.refresh();
    assert_eq!(overview.deck().blocked, None, "failed");

    // A session that Ludwig didn't start, after the run ended.
    overview.tick(60);
    hub.blocked(
        &overview.door("c"),
        "Stuck".into(),
        None,
        WaitsOn::Something,
        None,
    )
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
    assert!(
        !hub.unblocked(&a, wrong, None).unwrap(),
        "nothing to refuse"
    );
    assert_eq!(overview.log.read().unwrap(), [], "nothing to record");

    hub.blocked(
        &a,
        "Stuck".into(),
        Some(number("11")),
        WaitsOn::Something,
        None,
    )
    .unwrap();
    let refused = hub.unblocked(&a, wrong, None).unwrap_err();
    assert!(matches!(
        refused,
        HubError::Refused(Refusal::NotBlockedOn { .. })
    ));
    assert!(hub.unblocked(&a, Some(number("11")), None).unwrap());
    assert!(!hub.unblocked(&a, None, None).unwrap());

    // A block whose run ended is none.
    let ludwig = name("ludwig");
    hub.start(&ludwig, Conversation::New).unwrap();
    overview.tick(60);
    hub.blocked(
        &a,
        "Stuck".into(),
        Some(number("11")),
        WaitsOn::Something,
        None,
    )
    .unwrap();
    overview.tick(1);
    let Run::Running { id, .. } = hub.run_of(&ludwig).unwrap() else {
        panic!("it doesn't run");
    };
    hub.stop(&ludwig, &id).unwrap();
    assert!(!hub.unblocked(&a, wrong, None).unwrap(), "its run ended");
}

// What issues wait for (#31).

fn need(repo: &str, n: &str, title: Option<&str>, state: NeedState) -> Need {
    Need {
        repo: repo.into(),
        number: number(n),
        title: title.map(str::to_owned),
        state,
    }
}

fn held(repo: &str, n: &str, title: &str) -> HeldUp {
    HeldUp {
        repo: name(repo),
        number: number(n),
        title: title.into(),
    }
}

#[test]
fn a_card_shows_what_it_needs_in_its_own_repo_and_in_others() {
    let overview = Overview::listing(&["ludwig", "utsikt"]);
    overview.put(
        "ludwig",
        &[
            ("0001-a.md", "open", "[2, utsikt#8]", "Overview"),
            ("0002-b.md", "done", "", "Bus"),
        ],
    );
    overview.put("utsikt", &[("0008-a.md", "doing", "", "Typed events")]);
    let card = overview.card("ludwig", "1");
    assert_eq!(
        card.needs,
        [
            need("ludwig", "2", Some("Bus"), NeedState::Done),
            need("utsikt", "8", Some("Typed events"), NeedState::Doing),
        ]
    );
    assert_eq!(card.stage, Stage::Waiting);

    overview.put("utsikt", &[("0008-a.md", "done", "", "Typed events")]);
    assert_eq!(overview.stage("1"), Stage::Next, "all it needs is done");
}

#[test]
fn a_dropped_issue_has_no_card_and_what_needs_it_waits() {
    let overview = Overview::listing(&["ludwig"]);
    overview.put(
        "ludwig",
        &[
            ("0001-a.md", "open", "[7]", "Overview"),
            ("0007-b.md", "dropped\nwhy: serves no section", "[1]", "Bus"),
        ],
    );
    let numbers: Vec<_> = overview.cards().into_iter().map(|c| c.number).collect();
    assert_eq!(numbers, [number("1")]);
    let card = overview.card("ludwig", "1");
    let dropped = need("ludwig", "7", Some("Bus"), NeedState::Dropped);
    assert_eq!(card.needs, std::slice::from_ref(&dropped));
    assert_eq!(dropped.state.to_string(), "dropped");
    assert_eq!(card.stage, Stage::Waiting, "never ready");
    assert_eq!(card.holds_up, [], "a dropped issue waits for nothing");
    assert!(!card.cycle);
    assert!(matches!(
        overview.work_on("7"),
        Err(HubError::Work(WorkError::NotOpen { .. }))
    ));
}

#[test]
fn an_issue_that_cant_be_found_is_unknown_and_never_done() {
    let overview = Overview::listing(&["ludwig", "utsikt", "kiosk"]);
    overview.issues.put(
        "/projects/kiosk/issues",
        &[("0001-a.md", "---\nstatus: done\n---\n")],
    );
    overview.put(
        "ludwig",
        &[(
            "0001-a.md",
            "open",
            "[9, mdma#4, utsikt#3, kiosk#1]",
            "Overview",
        )],
    );
    let unknown = |repo, n| need(repo, n, None, NeedState::Unknown);
    let card = overview.card("ludwig", "1");
    assert_eq!(
        card.needs,
        [
            unknown("ludwig", "9"),
            unknown("mdma", "4"),
            unknown("utsikt", "3"),
            unknown("kiosk", "1"),
        ],
        "missing, not listed, no issues directory, a bad file"
    );
    assert_eq!(card.stage, Stage::Waiting);
}

#[test]
fn a_card_shows_the_issues_of_any_listed_repo_that_wait_for_it() {
    let overview = Overview::listing(&["ludwig", "utsikt"]);
    overview.put(
        "ludwig",
        &[
            ("0001-a.md", "open", "[utsikt#8]", "Overview"),
            ("0002-b.md", "doing", "[utsikt#8, 1]", "Bus"),
            ("0003-c.md", "done", "[utsikt#8]", "Old"),
        ],
    );
    overview.put(
        "utsikt",
        &[
            ("0007-a.md", "open", "[8]", "Events"),
            ("0008-b.md", "open", "", "Typed events"),
        ],
    );
    assert_eq!(
        overview.card("utsikt", "8").holds_up,
        [
            held("ludwig", "1", "Overview"),
            held("ludwig", "2", "Bus"),
            held("utsikt", "7", "Events"),
        ],
        "not the one that is done"
    );
    assert_eq!(
        overview.card("ludwig", "1").holds_up,
        [held("ludwig", "2", "Bus")]
    );
    assert_eq!(overview.card("ludwig", "2").holds_up, []);
}

#[test]
fn every_card_in_a_cycle_is_marked_and_waits() {
    let overview = Overview::listing(&["ludwig", "utsikt"]);
    overview.put(
        "ludwig",
        &[
            ("0001-a.md", "open", "[utsikt#2]", "One"),
            ("0003-c.md", "open", "[1]", "Three"),
            ("0004-d.md", "doing", "[4]", "Four"),
            ("0005-e.md", "done", "[6]", "Five"),
            ("0006-f.md", "open", "[5]", "Six"),
        ],
    );
    overview.put("utsikt", &[("0002-b.md", "open", "[ludwig#1]", "Two")]);
    let cycles: Vec<_> = overview
        .cards()
        .into_iter()
        .map(|card| (card.number, card.cycle, card.stage))
        .collect();
    assert_eq!(
        cycles,
        [
            (number("4"), true, doing(Presence::Unknown)),
            (number("6"), false, Stage::Next),
            (number("1"), true, Stage::Waiting),
            (number("3"), false, Stage::Waiting),
        ],
        "a done issue waits for nothing"
    );
    assert!(overview.card("utsikt", "2").cycle);
}

#[test]
fn a_chain_of_ten_thousand_issues_across_repos_is_folded_once() {
    const REPOS: [&str; 4] = ["ludwig", "utsikt", "kiosk", "beacon"];
    const LENGTH: usize = 10_000;
    let overview = Overview::listing(&REPOS);
    // The chain's issue i is #(i / 4 + 1) of repo i % 4, and needs issue i + 1; the last
    // one needs the first, unless `closed`.
    let put = |closed: bool| {
        let at = |i: usize| (REPOS[i % REPOS.len()], i / REPOS.len() + 1);
        let mut files: Vec<Vec<(String, String)>> = vec![Vec::new(); REPOS.len()];
        for i in 0..LENGTH {
            let (repo, n) = at((i + 1) % LENGTH);
            let needs = if closed && i == LENGTH - 1 {
                String::new()
            } else {
                format!("[{repo}#{n}]")
            };
            files[i % REPOS.len()].push((format!("{:04}-x.md", at(i).1), needs));
        }
        for (repo, files) in REPOS.iter().zip(&files) {
            let issues: Vec<_> = files
                .iter()
                .map(|(file, needs)| (file.as_str(), "open", needs.as_str(), "T"))
                .collect();
            overview.put(repo, &issues);
        }
    };
    put(false);
    for repo in REPOS {
        let cards = overview.cards_of(repo);
        assert_eq!(cards.len(), LENGTH / REPOS.len());
        assert!(cards.iter().all(|card| card.cycle), "{repo}");
    }
    assert_eq!(
        overview.card("ludwig", "1").holds_up,
        [held("beacon", "2500", "T")]
    );
    put(true);
    for repo in REPOS {
        assert!(
            overview.cards_of(repo).iter().all(|card| !card.cycle),
            "{repo}"
        );
    }
    assert_eq!(overview.stage("1"), Stage::Waiting);
    assert_eq!(overview.card("beacon", "2500").stage, Stage::Next);
}

#[test]
fn cards_go_doing_handed_next_then_waiting() {
    let overview = Overview::new();
    overview.put(
        "ludwig",
        &[
            ("0001-a.md", "open", "[9]", "One"),
            ("0002-b.md", "open", "", "Two"),
            ("0003-c.md", "doing", "[9]", "Three"),
            ("0004-d.md", "open", "[9]", "Four"),
            ("0005-e.md", "open", "", "Five"),
            ("0006-f.md", "open", "[9]", "Six"),
        ],
    );
    overview.listed(&[]);
    overview.work_on("6").unwrap();
    let numbers: Vec<_> = overview.cards().into_iter().map(|c| c.number).collect();
    let expected: Vec<_> = ["3", "6", "2", "5", "1", "4"].map(number).into();
    assert_eq!(numbers, expected);
}

#[test]
fn a_waiting_issue_is_handed_over_with_what_it_waits_for() {
    let overview = Overview::listing(&["ludwig", "utsikt"]);
    overview.put(
        "ludwig",
        &[
            ("0001-a.md", "open", "[2, 3, utsikt#8, mdma#4]", "Overview"),
            ("0002-b.md", "done", "", "Bus"),
            ("0003-c.md", "open", "", "Hooks"),
            ("0005-e.md", "open", "[2]", "Five"),
        ],
    );
    overview.put("utsikt", &[("0008-a.md", "doing", "", "Typed events")]);
    overview.listed(&[]);
    overview.work_on("1").unwrap();
    overview.work_on("5").unwrap();
    let texts: Vec<_> = overview.messages().into_iter().map(|m| m.text).collect();
    assert_eq!(
        texts,
        [
            "work on #5 (Five)",
            "work on #1 (Overview); it waits for ludwig#3 (open), utsikt#8 (doing), \
             mdma#4 (unknown)",
        ]
    );
}
