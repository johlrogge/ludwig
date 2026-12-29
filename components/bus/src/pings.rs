//! Ludwig's checks that a repo hears it, and what it did with the reply: which messages were
//! checks, the follow-up that it sent when the reply didn't fit the repo's deck, and that it
//! settled the check or told the coordinator. Decisions, so facts: a daemon that starts
//! again does none of it twice. Checks from before these facts are not known as such.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{Bus, Fact, MessageId, RepoName, Source, Subject, Value};

/// What Ludwig did with one of its checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStep {
    /// The message is a check.
    Sent,
    /// The reply didn't fit, and Ludwig asked the repo again in this message.
    FollowedUp { message: MessageId },
    /// The reply fits, or was made to: nobody needs to hear of it.
    Settled,
    /// It still didn't fit, and the coordinator was told.
    Told,
}

/// The checks of Ludwig's, by the id of the message.
pub(crate) type Pings = BTreeMap<MessageId, CheckFold>;

/// A check of Ludwig's that is neither settled nor told, as the bus folds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckFold {
    repo: RepoName,
    follow_up: Option<MessageId>,
}

/// A check whose reply Ludwig hasn't settled nor told yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ping<'a> {
    pub id: MessageId,
    pub repo: &'a RepoName,
    /// The repo's reply, if it gave one.
    pub reply: Option<&'a str>, // newtype: the repo's own text, as it gave it
    pub follow_up: Option<FollowUp<'a>>,
}

/// Ludwig's message that asked the repo again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUp<'a> {
    pub id: MessageId,
    pub at: DateTime<Utc>,
    pub reply: Option<&'a str>, // newtype: the repo's own text, as it gave it
}

impl Bus {
    /// The fact that records this step of Ludwig's with its check `ping` of the repo.
    pub fn ludwig_checks(
        &self,
        repo: RepoName,
        ping: MessageId,
        step: CheckStep,
        now: DateTime<Utc>,
    ) -> Fact {
        let value = Value::Check { ping, step };
        self.fact(Subject::Repo { repo }, value, now, Source::Ludwig)
    }

    /// Ludwig's checks that it hasn't settled nor told, oldest first.
    pub fn open_pings(&self) -> impl Iterator<Item = Ping<'_>> {
        self.pings.iter().map(|(id, check)| Ping {
            id: *id,
            repo: &check.repo,
            reply: self.reply_to(*id),
            follow_up: check.follow_up.and_then(|id| {
                let message = self.repo_messages.get(&id)?;
                Some(FollowUp {
                    id,
                    at: message.at,
                    reply: self.reply_to(id),
                })
            }),
        })
    }

    // newtype: the repo's own text, as it gave it
    fn reply_to(&self, message: MessageId) -> Option<&str> {
        let message = self.repo_messages.get(&message)?;
        message.reply.as_ref().map(|reply| reply.text.as_str())
    }

    /// Only Ludwig's own steps count. A check that is settled or told is no longer kept.
    pub(crate) fn fold_check(
        &mut self,
        repo: RepoName,
        ping: MessageId,
        step: CheckStep,
        source: Source,
    ) {
        match (step, source) {
            (CheckStep::Sent, Source::Ludwig) => {
                let follow_up = None;
                self.pings
                    .entry(ping)
                    .or_insert(CheckFold { repo, follow_up });
            }
            (CheckStep::FollowedUp { message }, Source::Ludwig) => {
                if let Some(check) = self.pings.get_mut(&ping) {
                    check.follow_up.get_or_insert(message);
                }
            }
            (CheckStep::Settled | CheckStep::Told, Source::Ludwig) => {
                self.pings.remove(&ping);
            }
            (_, Source::Operator | Source::Session | Source::Started) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Door, Sender, Speaker};
    use chrono::TimeZone;

    fn at(minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 29, 11, minute, 0).unwrap()
    }

    fn repo(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    fn of(name: &str) -> Speaker {
        let claim = Sender {
            id: format!("session-{name}").parse().unwrap(),
            dir: format!("/projects/{name}"),
            repo: repo(name),
        };
        Door::Shared.admit(claim, &Bus::default()).unwrap()
    }

    fn ping(bus: &mut Bus, minute: u32) -> MessageId {
        let (id, mut facts) = bus
            .ludwig_writes_to(repo("mdma"), |id| format!("Reply to {id}"), at(minute))
            .unwrap();
        facts.push(bus.ludwig_checks(repo("mdma"), id, CheckStep::Sent, at(minute)));
        bus.apply(facts);
        id
    }

    #[test]
    fn a_check_shows_its_reply_and_its_follow_up_until_it_ends() {
        let mut bus = Bus::default();
        let ping = ping(&mut bus, 0);
        let other = bus
            .ludwig_writes_to(repo("mdma"), |_| "Not a check".into(), at(0))
            .unwrap();
        bus.apply(other.1);
        bus.apply(
            bus.reply_from(&of("mdma"), ping, " Working ".into(), at(1))
                .unwrap(),
        );
        let open: Vec<_> = bus.open_pings().collect();
        let mdma = repo("mdma");
        let shown = Ping {
            id: ping,
            repo: &mdma,
            reply: Some(" Working "),
            follow_up: None,
        };
        assert_eq!(open, [shown], "only checks");

        let (again, mut facts) = bus
            .ludwig_writes_to(mdma.clone(), |_| "Again".into(), at(2))
            .unwrap();
        let step = CheckStep::FollowedUp { message: again };
        facts.push(bus.ludwig_checks(mdma.clone(), ping, step, at(2)));
        bus.apply(facts);
        bus.apply(
            bus.reply_from(&of("mdma"), again, "idle".into(), at(3))
                .unwrap(),
        );
        let open: Vec<_> = bus.open_pings().collect();
        let follow_up = FollowUp {
            id: again,
            at: at(2),
            reply: Some("idle"),
        };
        assert_eq!(open[0].follow_up, Some(follow_up));

        bus.apply([bus.ludwig_checks(mdma, ping, CheckStep::Told, at(4))]);
        assert_eq!(bus.open_pings().count(), 0);
    }

    #[test]
    fn only_ludwig_s_steps_count_and_they_are_read_where_written() {
        let mut bus = Bus::default();
        let ping = ping(&mut bus, 0);
        let subject = Subject::Repo { repo: repo("mdma") };
        let settled = Value::Check {
            ping,
            step: CheckStep::Settled,
        };
        let forged = bus.fact(subject, settled, at(1), Source::Operator);
        bus.apply([forged]);
        assert_eq!(bus.open_pings().count(), 1);
        for line in [
            r#"[{"repo":"mdma"},{"t":"Check","v":{"ping":3,"step":"sent"}},"2026-12-29T11:00:00Z","ludwig","Assert"]"#,
            r#"[{"repo":"mdma"},{"t":"Check","v":{"ping":3,"step":{"followed_up":{"message":4}}}},"2026-12-29T11:00:00Z","ludwig","Assert"]"#,
            r#"[{"repo":"mdma"},{"t":"Check","v":{"ping":3,"step":"settled"}},"2026-12-29T11:00:00Z","ludwig","Assert"]"#,
            r#"[{"repo":"mdma"},{"t":"Check","v":{"ping":3,"step":"told"}},"2026-12-29T11:00:00Z","ludwig","Assert"]"#,
        ] {
            let fact = Fact::from_line(line).unwrap();
            assert_eq!(fact.to_line().unwrap(), line);
        }
    }
}
