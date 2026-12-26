//! Which issue the sessions of a repo and their subagents work on, with `ludwig doing
//! --issue`: in memory, with a clock that the tests move.

use super::overview_tests::{Overview, name, number};
use super::*;
use ::sessions::Doing;

impl Overview {
    fn on(&self, speaker: &Speaker, agent: Option<&str>, n: &str) -> Result<(), HubError> {
        let agent = agent.map(str::to_owned);
        self.hub.on_issue(speaker, agent, number(n), None)
    }

    /// The deck's issues being worked on, as `(number, title, by, stale)`.
    fn on_issues(&self) -> Vec<(String, Option<String>, Vec<String>, bool)> {
        let on = self.deck().on_issues.into_iter();
        let shown = on.map(|on| (on.number.to_string(), on.title, on.by, on.stale));
        shown.collect()
    }
}

fn named(n: &str, title: &str) -> (String, Option<String>, Vec<String>, bool) {
    (format!("#{n}"), Some(title.into()), vec![], false)
}

/// #11 is marked as doing in the fixture.
fn stale_hooks() -> (String, Option<String>, Vec<String>, bool) {
    ("#11".into(), Some("Hooks".into()), vec![], true)
}

#[test]
fn an_issue_that_a_session_names_shows_on_its_deck_and_is_never_stored() {
    let overview = Overview::new();
    let a = overview.door("a");
    overview.on(&a, None, "#10").unwrap();
    let start = named("10", "Start sessions");
    assert_eq!(overview.on_issues(), [start.clone(), stale_hooks()]);
    assert_eq!(overview.deck().doing, None, "no text for it");
    assert_eq!(overview.log.read().unwrap().len(), 0);
    overview.on(&a, None, "11").unwrap();
    let hooks = named("11", "Hooks");
    assert_eq!(overview.on_issues(), [hooks], "the other replaces it");
}

#[test]
fn idle_keeps_the_issue_but_not_the_text() {
    let overview = Overview::new();
    let a = overview.door("a");
    overview.listed(&[("a", "ludwig", Some(Doing::Working))]);
    overview.hub.doing(&a, "Writing".into()).unwrap();
    overview.on(&a, None, "10").unwrap();
    overview.tick(1);
    overview.listed(&[("a", "ludwig", Some(Doing::Idle))]);
    assert_eq!(overview.deck().doing, None);
    let start = named("10", "Start sessions");
    assert_eq!(overview.on_issues(), [start, stale_hooks()]);
}

#[test]
fn each_session_and_subagent_names_its_own_and_shows_who_when_several_do() {
    let overview = Overview::new();
    let a = overview.door("a-session-with-a-long-id");
    let b = overview.door("b");
    overview.on(&a, None, "10").unwrap();
    overview.tick(1);
    overview.on(&a, Some("minion"), "11").unwrap();
    overview.tick(1);
    overview.on(&b, None, "10").unwrap();
    let by = |who: &[&str]| who.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        overview.on_issues(),
        [
            (
                "#10".into(),
                Some("Start sessions".into()),
                by(&["session b", "session a-sessio"]),
                false
            ),
            (
                "#11".into(),
                Some("Hooks".into()),
                by(&["agent minion"]),
                false
            ),
        ],
        "one per issue, the latest first"
    );
    let named = Stage::Doing {
        session: Presence::Unknown,
        stale: false,
    };
    assert_eq!(overview.stage("11"), named);
    overview.tick(1);
    overview.on(&a, Some("minion"), "10").unwrap();
    let on = overview.deck().on_issues;
    assert_eq!(on.len(), 2, "{on:?}");
    assert_eq!(
        on[0].by,
        by(&["agent minion", "session b", "session a-sessio"])
    );
    assert!(on[1].stale, "nobody names #11 now");
}

#[test]
fn an_issue_done_in_the_repos_issues_is_no_longer_worked_on() {
    let overview = Overview::new();
    let a = overview.door("a");
    overview.on(&a, None, "10").unwrap();
    let issues = [
        ("0010-a.md", "done", "", "Start sessions"),
        ("0011-b.md", "doing", "", "Hooks"),
    ];
    overview.put("ludwig", &issues);
    assert_eq!(overview.on_issues(), [stale_hooks()]);
    let reopened = [("0010-a.md", "open", "", "Start sessions")];
    overview.put("ludwig", &reopened);
    assert_eq!(overview.on_issues(), [], "ended, not hidden");
}

#[test]
fn an_issue_ends_with_the_run_of_the_session_that_named_it() {
    let overview = Overview::new();
    let ludwig = name("ludwig");
    overview.hub.start(&ludwig, Conversation::New).unwrap();
    overview.tick(1);
    overview.on(&overview.door("a"), None, "10").unwrap();
    overview.hub.refresh();
    overview.tick(1);
    let Run::Running { id, .. } = overview.hub.run_of(&ludwig).unwrap() else {
        panic!("it doesn't run");
    };
    overview.hub.stop(&ludwig, &id).unwrap();
    overview.tick(1);
    overview.hub.refresh();
    assert_eq!(overview.on_issues(), [stale_hooks()]);
}

#[test]
fn a_dropped_issue_cant_be_named() {
    let overview = Overview::new();
    let dropped = ("0013-d.md", "dropped\nwhy: out of scope", "", "Old idea");
    overview.put("ludwig", &[dropped]);
    let refused = overview.on(&overview.door("a"), None, "13").unwrap_err();
    assert_eq!(refused.to_string(), "#13 of ludwig is dropped");
}

#[test]
fn only_an_issue_that_the_repo_has_and_isnt_done_can_be_named() {
    let overview = Overview::new();
    let a = overview.door("a");
    let unknown = overview.on(&a, None, "99").unwrap_err();
    assert_eq!(
        unknown.to_string(),
        "ludwig has no issue #99 among the issues that can be read now"
    );
    let done = overview.on(&a, None, "12").unwrap_err();
    assert_eq!(done.to_string(), "#12 of ludwig is done");
    let bad = overview.on(&a, Some("a b"), "10");
    assert!(matches!(bad, Err(HubError::Doing(DoingError::BadAgentId))));
    let stranger = overview.hub.admit(
        &Door::Shared,
        Sender {
            id: "s".parse().unwrap(),
            dir: "/projects/stranger".into(),
            repo: name("stranger"),
        },
    );
    let refused = overview.on(&stranger.unwrap(), None, "10").unwrap_err();
    assert!(matches!(
        refused,
        HubError::OnIssue(OnIssueError::NotListed(_))
    ));
    assert_eq!(overview.on_issues(), [stale_hooks()]);
}

#[test]
fn a_claim_never_replaces_the_issue_of_a_proven_session_nor_adds_its_subagents() {
    let overview = Overview::new();
    overview.on(&overview.door("a"), None, "10").unwrap();
    let doing = overview.door("b");
    overview.hub.doing(&doing, "Writing".into()).unwrap();
    let claimed = |id: &str| {
        let claim = Sender {
            id: id.parse().unwrap(),
            dir: "/projects/ludwig".into(),
            repo: name("ludwig"),
        };
        overview.hub.admit(&Door::Shared, claim).unwrap()
    };
    let proven = |refused: Result<(), HubError>| {
        matches!(
            refused,
            Err(HubError::OnIssue(OnIssueError::Doing(DoingError::Proven)))
        )
    };
    assert!(proven(overview.on(&claimed("a"), None, "11")));
    assert!(proven(overview.on(&claimed("a"), Some("minion"), "11")));
    assert!(proven(overview.on(&claimed("b"), Some("minion"), "11")));
    let start = named("10", "Start sessions");
    assert_eq!(overview.on_issues(), [start, stale_hooks()]);
    overview.on(&doing, Some("minion"), "11").unwrap();
}

#[test]
fn an_issue_marked_doing_that_nobody_names_is_stale() {
    let overview = Overview::new();
    assert_eq!(overview.on_issues(), [stale_hooks()]);
    let stale = Stage::Doing {
        session: Presence::Unknown,
        stale: true,
    };
    assert_eq!(overview.stage("11"), stale);
}

#[test]
fn the_issue_of_an_unproven_session_ends_after_half_an_hour_unheard_but_not_while_it_polls() {
    let overview = Overview::new();
    let claim = |id: &str| Sender {
        id: id.parse().unwrap(),
        dir: "/projects/ludwig".into(),
        repo: name("ludwig"),
    };
    let a = overview.hub.admit(&Door::Shared, claim("a")).unwrap();
    let b = overview.hub.admit(&Door::Shared, claim("b")).unwrap();
    overview.on(&a, None, "10").unwrap();
    overview.on(&b, None, "11").unwrap();
    for _ in 0..4 {
        overview.tick(10 * 60);
        overview.hub.next_message(&b);
        overview.hub.refresh_issues();
    }
    let on = overview.deck().on_issues;
    let numbers: Vec<_> = on.iter().map(|on| on.number.to_string()).collect();
    assert_eq!(numbers, ["#11"], "a is gone, b polls");
}

#[test]
fn claims_that_fill_the_cap_never_lock_out_a_proven_session() {
    let overview = Overview::new();
    let claim = |id: &str| {
        let sender = Sender {
            id: id.parse().unwrap(),
            dir: "/projects/ludwig".into(),
            repo: name("ludwig"),
        };
        overview.hub.admit(&Door::Shared, sender).unwrap()
    };
    for n in 0..progress::MOST_NAMING {
        overview.tick(1);
        overview.hub.refresh_issues();
        overview
            .on(&claim(&format!("claim-{n}")), None, "10")
            .unwrap();
    }
    let refused = overview.on(&claim("one-more"), None, "10");
    assert!(matches!(
        refused,
        Err(HubError::OnIssue(OnIssueError::TooMany(_)))
    ));
    overview.tick(1);
    overview.hub.refresh_issues();
    overview.on(&overview.door("a"), None, "11").unwrap();
    let on = overview.deck().on_issues;
    let by: Vec<_> = on.iter().flat_map(|on| on.by.clone()).collect();
    assert!(by.contains(&"session a".to_owned()), "{by:?}");
    assert!(
        !by.contains(&"session claim-0".to_owned()),
        "the oldest claim is out"
    );
    assert!(by.contains(&"session claim-1".to_owned()));
    assert_eq!(by.len(), progress::MOST_NAMING);
}

#[test]
fn an_issue_with_a_text_is_taken_whole_or_not_at_all() {
    let overview = Overview::new();
    let a = overview.door("a");
    let with = |speaker: &Speaker, n: &str, text: &str| {
        let text = Some(text.to_owned());
        overview.hub.on_issue(speaker, None, number(n), text)
    };
    overview.hub.doing(&a, "Proven".into()).unwrap();
    let claim = Sender {
        id: "a".parse().unwrap(),
        dir: "/projects/ludwig".into(),
        repo: name("ludwig"),
    };
    let claimed = overview.hub.admit(&Door::Shared, claim).unwrap();
    assert!(
        with(&claimed, "10", "Claimed").is_err(),
        "the text is refused"
    );
    assert!(with(&a, "10", "a\nb").is_err(), "the text is unfit");
    assert!(with(&a, "99", "Writing").is_err(), "the issue is unknown");
    assert_eq!(overview.on_issues(), [stale_hooks()]);
    let doing = || overview.deck().doing.map(|doing| doing.text);
    assert_eq!(doing().as_deref(), Some("Proven"));
    with(&a, "10", "Writing").unwrap();
    assert_eq!(doing().as_deref(), Some("Writing"));
    assert_eq!(overview.on_issues()[0], named("10", "Start sessions"));
}
