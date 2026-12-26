//! A repo whose session can't go on: what it said, until it goes on. The coordinator hears
//! of it at once, as a message from that repo.

use chrono::{DateTime, Utc};
use issue::IssueNumber;

use crate::{Bus, Fact, Refusal, RepoName, Speaker, Value, not_empty};

/// The latest block of a repo that no session of it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub reason: String,
    pub at: DateTime<Utc>,
    /// An issue of the repo.
    pub issue: Option<IssueNumber>,
    /// Whether it is proven that a session of the repo said it, and not only what the session
    /// says: it came through the repo's own door.
    pub proven: bool,
}

impl Block {
    /// Whether going on with `issue` ends it: without an issue, any block ends.
    fn ended_by(&self, issue: Option<IssueNumber>) -> bool {
        issue.is_none() || issue == self.issue
    }
}

impl Bus {
    /// The facts that record that the speaker's repo can't go on, and a message from it to
    /// the `coordinator` that says so. A coordinator that is blocked itself gets none: only
    /// the operator sees it then.
    pub fn blocked(
        &self,
        speaker: &Speaker,
        reason: String,
        issue: Option<IssueNumber>,
        coordinator: &RepoName,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, Refusal> {
        let reason = not_empty(reason)?;
        let told = (speaker.repo() != coordinator).then(|| Value::Status {
            id: self.next_id(),
            text: match issue {
                Some(issue) => format!("blocked on {issue}: {reason}"),
                None => format!("blocked: {reason}"),
            },
            to: Some(coordinator.clone()),
            issue,
            key: None,
        });
        let block = Value::Blocked {
            reason,
            issue,
            key: None,
        };
        Ok(self.by_session(speaker, [block].into_iter().chain(told), now))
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
            Value::Blocked { reason, issue, .. } => {
                let reason = reason.clone();
                let issue = *issue;
                let block = Block {
                    reason,
                    at,
                    issue,
                    proven,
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
    use crate::{Door, Sender, Wants};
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
        let ludwig = repo("ludwig");
        let facts = bus.blocked(&of(name), reason.into(), about, &ludwig, at(minute));
        bus.apply(facts.unwrap());
    }

    #[test]
    fn a_block_is_read_where_it_is_written_and_old_lines_still_read() {
        for line in [
            r#"["s",{"t":"Blocked","v":{"reason":"No network","issue":13}},"2026-12-22T11:00:00Z","started","Assert"]"#,
            r#"["s",{"t":"Blocked","v":{"reason":"No network"}},"2026-12-22T11:00:00Z","session","Assert"]"#,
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
        let refused = bus.blocked(&of("mdma"), " ".into(), None, &repo("ludwig"), at(0));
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
        let facts = bus.blocked(&utsikt, "Stuck".into(), None, &repo("ludwig"), at(1));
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
