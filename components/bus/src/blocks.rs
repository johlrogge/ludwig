//! A repo whose session can't go on: what it said, and what it waits on, until it goes on.
//! The coordinator hears of it at once, as a message from that repo, unless it waits for the
//! operator's answer to an open question or document.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use issue::IssueNumber;
use serde::{Deserialize, Serialize};

use crate::{
    Bus, Fact, Kind, MessageId, Refusal, RepoName, Source, Speaker, State, Subject, Value,
    not_empty,
};

/// What a block waits on. Lines from before it say nothing, which is [`Self::Something`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitsOn {
    /// Anything that is neither the operator nor a repo.
    #[default]
    Something,
    /// The operator's answer to a question or a document of the repo.
    Operator,
    /// Another repo.
    Repo(RepoName),
}

impl WaitsOn {
    // newtype: a predicate, for serde's skip_serializing_if
    pub fn is_something(&self) -> bool {
        *self == Self::Something
    }
}

/// `operator`, or the name of a repo.
impl FromStr for WaitsOn {
    type Err = crate::BadRepoName;

    fn from_str(on: &str) -> Result<Self, Self::Err> {
        match on {
            crate::repo::OPERATOR => Ok(Self::Operator),
            repo => repo.parse().map(Self::Repo),
        }
    }
}

impl fmt::Display for WaitsOn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Something => f.write_str("something"),
            Self::Operator => f.write_str(crate::repo::OPERATOR),
            Self::Repo(repo) => repo.fmt(f),
        }
    }
}

/// A question or a document to the operator that is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Awaited {
    pub id: MessageId,
    pub kind: AwaitedKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AwaitedKind {
    Question,
    Document,
}

/// Where a block on the operator stands, from the repo's questions and documents to them.
/// Only one that is open and not put off holds the block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Awaiting {
    /// These are open and not put off, oldest first.
    Held(Vec<Awaited>),
    /// Only these are open, and the operator put them off, the last at `at`.
    PutOff {
        awaited: Vec<Awaited>,
        at: DateTime<Utc>,
    },
    /// None is open, and the operator closed the last at `at`, since the block was said.
    Answered { at: DateTime<Utc> },
    /// None is open, and none was closed since the block was said.
    Unasked,
}

/// What Ludwig tells the coordinator of a standing block on the operator, once per block
/// each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockNews {
    /// The operator put off all that it waits for, after it was said.
    PutOff,
    /// The operator answered all that it waited for, and it still stands a while after.
    Answered,
}

/// The latest block of a repo that no session of it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub reason: String,
    pub at: DateTime<Utc>,
    /// An issue of the repo.
    pub issue: Option<IssueNumber>,
    pub on: WaitsOn,
    /// Whether it is proven that a session of the repo said it, and not only what the session
    /// says: it came through the repo's own door.
    pub proven: bool,
    /// What Ludwig told the coordinator of it.
    pub told: BTreeSet<BlockNews>,
}

impl Block {
    /// Whether going on with `issue` ends it: without an issue, any block ends.
    fn ended_by(&self, issue: Option<IssueNumber>) -> bool {
        issue.is_none() || issue == self.issue
    }
}

impl Bus {
    /// The facts that record that the speaker's repo can't go on, and a message from it to
    /// the `coordinator` that says so and what of its claim holds. None if it waits for the
    /// operator and has a question or a document open to them: the operator sees it then,
    /// as does a coordinator that is blocked itself.
    pub fn blocked(
        &self,
        speaker: &Speaker,
        reason: String,
        issue: Option<IssueNumber>,
        on: WaitsOn,
        coordinator: &RepoName,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, Refusal> {
        let reason = not_empty(reason)?;
        let repo = speaker.repo();
        let unheld = " (it says it waits for the operator, but has no open question to them)";
        let held = match &on {
            WaitsOn::Something => Some(String::new()),
            WaitsOn::Operator => match self.awaiting(repo, now) {
                Awaiting::Held(_) => None,
                Awaiting::PutOff { .. } => {
                    Some(" (it waits on a question the operator put off)".into())
                }
                Awaiting::Answered { .. } | Awaiting::Unasked => Some(unheld.into()),
            },
            WaitsOn::Repo(other) if self.has_asked(repo, other) => Some(format!(
                " (it waits for {other}, and has an open question to it)"
            )),
            WaitsOn::Repo(other) => Some(format!(
                " (it waits for {other}, but has no open question to it)"
            )),
        };
        let told = held
            .filter(|_| repo != coordinator)
            .map(|held| Value::Status {
                id: self.next_id(),
                text: match issue {
                    Some(issue) => format!("blocked on {issue}: {reason}{held}"),
                    None => format!("blocked: {reason}{held}"),
                },
                to: Some(coordinator.clone()),
                issue,
                key: None,
            });
        let block = Value::Blocked {
            reason,
            issue,
            on,
            key: None,
        };
        Ok(self.by_session(speaker, [block].into_iter().chain(told), now))
    }

    /// Where a block of the repo on the operator, said at `since`, stands.
    pub fn awaiting(&self, repo: &RepoName, since: DateTime<Utc>) -> Awaiting {
        let (mut held, mut put_off, mut answered) = (Vec::new(), Vec::new(), None);
        let mut put_off_at = None;
        for (id, message) in &self.messages {
            let kind = match message.kind {
                Kind::Question { .. } => AwaitedKind::Question,
                Kind::Document { .. } => AwaitedKind::Document,
                Kind::Status => continue,
            };
            if self.repo_of(message) != Some(repo) {
                continue;
            }
            let awaited = Awaited { id: *id, kind };
            match message.kind.state() {
                Some(State::Open { later: false }) => held.push(awaited),
                Some(State::Open { later: true }) => {
                    put_off.push(awaited);
                    put_off_at = put_off_at.max(message.put_off);
                }
                Some(State::Closed { at, .. }) if at >= since => answered = answered.max(Some(at)),
                Some(State::Closed { .. }) | None => {}
            }
        }
        match (held.is_empty(), put_off_at, answered) {
            (false, _, _) => Awaiting::Held(held),
            (true, Some(at), _) => Awaiting::PutOff {
                awaited: put_off,
                at,
            },
            (true, None, Some(at)) => Awaiting::Answered { at },
            (true, None, None) => Awaiting::Unasked,
        }
    }

    /// Whether `repo` has a question to `other` that has no answer.
    // newtype: a predicate
    pub fn has_asked(&self, repo: &RepoName, other: &RepoName) -> bool {
        let asked = |message: &crate::RepoMessage| {
            message.to == *other && message.is_open() && message.sender() == Some(repo)
        };
        self.repo_messages.values().any(asked)
    }

    /// The facts that record that the speaker's repo goes on: none if it isn't blocked.
    /// With an issue, only a block about that issue ends.
    pub fn unblocked(
        &self,
        speaker: &Speaker,
        issue: Option<IssueNumber>,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, Refusal> {
        let repo = speaker.repo();
        let Some(block) = self.blocks.get(repo) else {
            return Ok(Vec::new());
        };
        if let Some(issue) = issue.filter(|_| !block.ended_by(issue)) {
            let repo = repo.clone();
            return Err(Refusal::NotBlockedOn { repo, issue });
        }
        Ok(self.by_session(speaker, [Value::Unblocked { issue, key: None }], now))
    }

    /// The fact that records that Ludwig told the coordinator this news of the repo's block.
    pub fn ludwig_told_block(&self, repo: RepoName, news: BlockNews, now: DateTime<Utc>) -> Fact {
        let value = Value::BlockTold { news };
        self.fact(Subject::Repo { repo }, value, now, Source::Ludwig)
    }

    pub(crate) fn fold_block_told(&mut self, repo: &RepoName, news: BlockNews) {
        if let Some(block) = self.blocks.get_mut(repo) {
            block.told.insert(news);
        }
    }

    /// Every repo's block.
    pub fn blocks(&self) -> impl Iterator<Item = (&RepoName, &Block)> {
        self.blocks.iter()
    }

    /// The repo's block, if it has one.
    pub fn block_of(&self, repo: &RepoName) -> Option<&Block> {
        self.blocks.get(repo)
    }

    /// Fold in what a session of `repo` said, `proven` if it came through the repo's own
    /// door: a block, its end, or a status to the operator, which ends it too.
    pub(crate) fn fold_block(
        &mut self,
        repo: Option<&RepoName>,
        proven: bool,
        value: &Value,
        at: DateTime<Utc>,
    ) {
        let Some(repo) = repo else { return };
        match value {
            Value::Blocked {
                reason, issue, on, ..
            } => {
                let block = Block {
                    reason: reason.clone(),
                    at,
                    issue: *issue,
                    on: on.clone(),
                    proven,
                    told: BTreeSet::new(),
                };
                self.blocks.insert(repo.clone(), block);
            }
            Value::Unblocked { issue, .. } => {
                if self.blocks.get(repo).is_some_and(|b| b.ended_by(*issue)) {
                    self.blocks.remove(repo);
                }
            }
            Value::Status { to: None, .. } => {
                self.blocks.remove(repo);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ask, Door, Sender, Wants};
    use chrono::TimeZone;

    fn at(minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 11, minute, 0).unwrap()
    }

    fn repo(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    fn issue(n: &str) -> Option<IssueNumber> {
        Some(n.parse().unwrap())
    }

    fn of(name: &str) -> Speaker {
        let claim = Sender {
            id: format!("session-{name}").parse().unwrap(),
            dir: format!("/projects/{name}"),
            repo: repo(name),
        };
        Door::Shared.admit(claim, &Bus::default()).unwrap()
    }

    fn block(bus: &mut Bus, name: &str, reason: &str, about: Option<IssueNumber>, minute: u32) {
        block_on(bus, name, reason, about, WaitsOn::Something, minute);
    }

    fn block_on(
        bus: &mut Bus,
        name: &str,
        reason: &str,
        about: Option<IssueNumber>,
        on: WaitsOn,
        minute: u32,
    ) {
        let ludwig = repo("ludwig");
        let facts = bus.blocked(&of(name), reason.into(), about, on, &ludwig, at(minute));
        bus.apply(facts.unwrap());
    }

    fn told(bus: &Bus) -> Vec<String> {
        bus.untaken(&of("ludwig")).map(|m| m.text).collect()
    }

    fn ask(bus: &mut Bus, name: &str, to: Option<RepoName>, minute: u32) -> MessageId {
        let (id, facts) = bus
            .ask(&of(name), Ask::new(to, "Which?"), vec![], at(minute))
            .unwrap();
        bus.apply(facts);
        id
    }

    #[test]
    fn a_block_on_the_operator_with_an_open_question_tells_the_coordinator_nothing() {
        let mut bus = Bus::default();
        let question = ask(&mut bus, "mdma", None, 0);
        block_on(
            &mut bus,
            "mdma",
            "Which board?",
            issue("4"),
            WaitsOn::Operator,
            1,
        );
        assert_eq!(told(&bus), Vec::<String>::new());
        let shown = bus.block_of(&repo("mdma")).unwrap();
        assert_eq!(shown.on, WaitsOn::Operator);
        let awaited = Awaited {
            id: question,
            kind: AwaitedKind::Question,
        };
        let awaiting = |bus: &Bus| bus.awaiting(&repo("mdma"), at(1));
        assert_eq!(awaiting(&bus), Awaiting::Held(vec![awaited]));

        // The answer leaves the block: the repo says when it goes on.
        bus.apply(bus.reply(question, "That".into(), at(2)).unwrap());
        assert_eq!(awaiting(&bus), Awaiting::Answered { at: at(2) });
        assert!(bus.block_of(&repo("mdma")).is_some());
        assert_eq!(bus.awaiting(&repo("mdma"), at(3)), Awaiting::Unasked);
    }

    #[test]
    fn a_question_put_off_holds_no_block() {
        let mut bus = Bus::default();
        let question = ask(&mut bus, "mdma", None, 0);
        bus.apply(bus.later(question, true, at(1)).unwrap());
        block_on(&mut bus, "mdma", "Which board?", None, WaitsOn::Operator, 2);
        assert_eq!(
            told(&bus),
            ["blocked: Which board? (it waits on a question the operator put off)"]
        );
        let awaited = Awaited {
            id: question,
            kind: AwaitedKind::Question,
        };
        let awaiting = bus.awaiting(&repo("mdma"), at(2));
        let at = at(1);
        assert_eq!(
            awaiting,
            Awaiting::PutOff {
                awaited: vec![awaited],
                at
            }
        );
    }

    #[test]
    fn a_block_on_the_operator_without_an_open_question_tells_the_coordinator_so() {
        let mut bus = Bus::default();
        // Another repo's question is not this one's.
        ask(&mut bus, "utsikt", None, 0);
        // Nor is one to a repo.
        ask(&mut bus, "mdma", Some(repo("utsikt")), 0);
        block_on(&mut bus, "mdma", "Which board?", None, WaitsOn::Operator, 1);
        assert_eq!(
            told(&bus),
            [
                "blocked: Which board? (it says it waits for the operator, but has no open \
              question to them)"
            ]
        );
    }

    #[test]
    fn a_block_on_a_repo_tells_the_coordinator_whether_it_asked_that_repo() {
        let mut bus = Bus::default();
        let utsikt = WaitsOn::Repo(repo("utsikt"));
        block_on(&mut bus, "mdma", "No h()", None, utsikt.clone(), 0);
        ask(&mut bus, "mdma", Some(repo("utsikt")), 1);
        block_on(&mut bus, "mdma", "No h()", issue("4"), utsikt, 2);
        assert_eq!(
            told(&bus),
            [
                "blocked: No h() (it waits for utsikt, but has no open question to it)",
                "blocked on #4: No h() (it waits for utsikt, and has an open question to it)",
            ]
        );
    }

    #[test]
    fn what_a_block_waits_on_is_operator_or_a_repo() {
        assert_eq!("operator".parse(), Ok(WaitsOn::Operator));
        assert_eq!("utsikt".parse(), Ok(WaitsOn::Repo(repo("utsikt"))));
        assert!("a/b".parse::<WaitsOn>().is_err());
        for on in [WaitsOn::Operator, WaitsOn::Repo(repo("utsikt"))] {
            assert_eq!(on.to_string().parse(), Ok(on));
        }
    }

    #[test]
    fn a_block_is_read_where_it_is_written_and_old_lines_still_read() {
        for line in [
            r#"["s",{"t":"Blocked","v":{"reason":"No network","issue":13}},"2026-12-22T11:00:00Z","started","Assert"]"#,
            r#"["s",{"t":"Blocked","v":{"reason":"No network"}},"2026-12-22T11:00:00Z","session","Assert"]"#,
            r#"["s",{"t":"Blocked","v":{"reason":"Which?","on":"operator"}},"2026-12-22T11:00:00Z","session","Assert"]"#,
            r#"["s",{"t":"Blocked","v":{"reason":"No h()","on":{"repo":"utsikt"}}},"2026-12-22T11:00:00Z","session","Assert"]"#,
            r#"[{"repo":"mdma"},{"t":"BlockTold","v":{"news":"put_off"}},"2026-12-22T11:00:00Z","ludwig","Assert"]"#,
            r#"["s",{"t":"Unblocked","v":{"issue":13}},"2026-12-22T11:00:00Z","session","Assert"]"#,
            r#"["s",{"t":"Unblocked","v":{}},"2026-12-22T11:00:00Z","session","Assert"]"#,
        ] {
            let fact = Fact::from_line(line).unwrap();
            assert_eq!(fact.to_line().unwrap(), line);
        }
        let old = include_str!("../tests/old.jsonl");
        let facts = old.lines().map(|line| Fact::from_line(line).unwrap());
        assert_eq!(Bus::replay(facts).blocks.len(), 0);
    }

    #[test]
    fn a_block_tells_the_coordinator_at_once() {
        let mut bus = Bus::default();
        block(
            &mut bus,
            "mdma",
            "The auto mode check denies git push",
            issue("4"),
            0,
        );
        let shown = bus.block_of(&repo("mdma")).unwrap();
        assert_eq!(shown.reason, "The auto mode check denies git push");
        assert_eq!((shown.at, shown.issue), (at(0), issue("4")));

        let told: Vec<_> = bus.untaken(&of("ludwig")).collect();
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].from, Some(repo("mdma")));
        assert_eq!(
            told[0].text,
            "blocked on #4: The auto mode check denies git push"
        );
        assert_eq!(told[0].wants, Wants::Nothing);
        let threads = bus.threads(&repo("ludwig"));
        assert_eq!(threads.untaken, 1);

        block(&mut bus, "utsikt", "No deno", None, 1);
        let told: Vec<_> = bus.untaken(&of("ludwig")).map(|m| m.text).collect();
        assert_eq!(told[1], "blocked: No deno");
    }

    #[test]
    fn the_coordinators_own_block_is_for_the_operator_only() {
        let mut bus = Bus::default();
        block(&mut bus, "ludwig", "No network", None, 0);
        assert!(bus.block_of(&repo("ludwig")).is_some());
        assert_eq!(bus.untaken(&of("ludwig")).count(), 0);
    }

    #[test]
    fn a_block_needs_a_reason() {
        let bus = Bus::default();
        let on = WaitsOn::Something;
        let refused = bus.blocked(&of("mdma"), " ".into(), None, on, &repo("ludwig"), at(0));
        assert_eq!(refused, Err(Refusal::EmptyText));
    }

    #[test]
    fn a_block_lasts_until_the_repo_goes_on_or_says_a_status() {
        let mut bus = Bus::default();
        let mdma = of("mdma");
        block(&mut bus, "mdma", "Stuck", None, 0);
        // A message to another repo is no status.
        let (_, facts) = bus
            .say(&mdma, Some(repo("utsikt")), "Hi".into(), None, at(1))
            .unwrap();
        bus.apply(facts);
        assert!(bus.block_of(&repo("mdma")).is_some());
        // Nor is another repo's status.
        let (_, facts) = bus
            .say(&of("utsikt"), None, "Building".into(), None, at(1))
            .unwrap();
        bus.apply(facts);
        assert!(bus.block_of(&repo("mdma")).is_some());

        let (_, facts) = bus
            .say(&mdma, None, "Building again".into(), None, at(2))
            .unwrap();
        bus.apply(facts);
        assert_eq!(bus.block_of(&repo("mdma")), None);

        block(&mut bus, "mdma", "Stuck again", None, 3);
        bus.apply(bus.unblocked(&mdma, None, at(4)).unwrap());
        assert_eq!(bus.block_of(&repo("mdma")), None);
        assert_eq!(
            bus.unblocked(&mdma, None, at(5)),
            Ok(vec![]),
            "nothing to end"
        );
    }

    #[test]
    fn going_on_with_an_issue_ends_only_a_block_about_it() {
        let mut bus = Bus::default();
        let mdma = of("mdma");
        block(&mut bus, "mdma", "Stuck", issue("4"), 0);
        assert_eq!(
            bus.unblocked(&mdma, issue("5"), at(1)),
            Err(Refusal::NotBlockedOn {
                repo: repo("mdma"),
                issue: issue("5").unwrap()
            })
        );
        bus.apply(bus.unblocked(&mdma, issue("4"), at(1)).unwrap());
        assert_eq!(bus.block_of(&repo("mdma")), None);

        block(&mut bus, "mdma", "Stuck", None, 2);
        assert!(bus.unblocked(&mdma, issue("4"), at(3)).is_err());
    }

    #[test]
    fn a_block_is_proven_only_through_the_repos_own_door() {
        let mut bus = Bus::default();
        block(&mut bus, "mdma", "Stuck", None, 0);
        assert!(!bus.block_of(&repo("mdma")).unwrap().proven);

        let claim = Sender {
            id: "session-u".parse().unwrap(),
            dir: "/projects/utsikt".into(),
            repo: repo("utsikt"),
        };
        let utsikt = Door::Of(repo("utsikt")).admit(claim, &bus).unwrap();
        let on = WaitsOn::Something;
        let facts = bus.blocked(&utsikt, "Stuck".into(), None, on, &repo("ludwig"), at(1));
        bus.apply(facts.unwrap());
        assert!(bus.block_of(&repo("utsikt")).unwrap().proven);
    }

    #[test]
    fn a_later_block_replaces_the_earlier() {
        let mut bus = Bus::default();
        block(&mut bus, "mdma", "One", issue("4"), 0);
        block(&mut bus, "mdma", "Two", None, 1);
        let shown = bus.block_of(&repo("mdma")).unwrap();
        assert_eq!((shown.reason.as_str(), shown.issue), ("Two", None));
    }
}
