//! One deck per repo, one card per issue that isn't done: from the bus, what runs, what
//! the sessions do, the issue and goals files and the calls that sessions make while they
//! wait.

use std::fmt::Display;

use bus::view::show_time;
use bus::{Awaited, Awaiting, Bus, MessageId, RepoName, WaitsOn};
use chrono::{DateTime, TimeZone, Utc};
use issue::{Issue, IssueNumber, Shelf, Status};
use palette::Color;
use runner::Run;
use serde::Serialize;

use crate::calls::Calls;
use crate::checks::{Checks, NotResponding};
use crate::goal_tree::Goals;
use crate::graph::{Graph, HeldUp, Need};
use crate::issues::Shelves;
use crate::now::{Now, Nows};
use crate::progress::{self, Progress, UNHEARD};
use crate::roadmap_tree::Roadmap;
use crate::runs::{Runs, Stale};
use crate::sessions::{Activities, Activity};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Deck {
    pub repo: RepoName,
    /// `None` for a repo that isn't listed.
    pub color: Option<Color>,
    pub session: Presence,
    /// What it does now, and since when.
    pub now: Now,
    /// When a session of it was last heard from.
    pub last_seen: Option<String>,
    /// Whether a session of it waits for its next message now.
    pub listening: bool,
    /// Its session didn't take Ludwig's check in time, and what Ludwig did about it.
    pub not_responding: Option<NotResponding>,
    /// Its questions that a session of it waits for an answer to now.
    pub asking: Vec<MessageId>,
    /// Its questions and documents that wait for the operator, not those put off, and its
    /// push that waits for him.
    pub for_you: usize,
    /// Messages to it that no session has taken.
    pub untaken: usize,
    /// What a session of it said it can't go on with, until one goes on or says a status,
    /// or the run that the session was of ends.
    pub blocked: Option<Blocked>,
    /// What a session of it said it does now, the latest if several did; until that session
    /// says a status, is blocked, or ends.
    pub doing: Option<NowDoing>,
    /// The issues that its sessions and their subagents said they work on, the latest
    /// first, then those marked as doing that none names; at most [`MOST_ON_ISSUES`].
    pub on_issues: Vec<OnIssue>,
    /// How many more there are than those.
    pub more_on_issues: usize,
    /// The hosts that its session may reach by SSH, as `user@name`. Never the key.
    pub ssh: Vec<String>,
    /// Its newest runs of commands with a secret, newest first.
    pub runs: Vec<crate::RunLine>,
    /// What it has that its remote doesn't, as the last look found: "to push: develop
    /// +3, master +1, tag 0.69.1", "never pushed to origin"; `None` if all is pushed, and
    /// before a look or after one that failed.
    pub to_push: Option<::pushes::Line>,
    pub issues: Issues,
    pub goals: Goals,
    pub roadmap: Roadmap,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Blocked {
    pub reason: String,
    /// When it was said.
    pub at: String,
    pub issue: Option<IssueNumber>,
    /// Whether it is proven that a session of the repo said it: it came through the socket
    /// that only that repo's session has.
    pub proven: bool,
    pub waits: Waits,
}

/// What a block waits on, and where that stands, as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Waits {
    /// Neither the operator nor a repo.
    Something,
    /// The operator's answer to these questions and documents of the repo, open and not
    /// put off, oldest first.
    Held {
        awaited: Vec<Awaited>,
    },
    /// The operator's answer, but he put off all that is open of the repo: these.
    PutOff {
        awaited: Vec<Awaited>,
    },
    /// The operator's answer, and he answered all since the block was said; it hasn't gone
    /// on yet.
    Answered,
    /// The operator's answer, but the repo asked him nothing since the block was said.
    Unasked,
    Repo {
        repo: RepoName,
    },
}

impl Waits {
    fn of(bus: &Bus, repo: &RepoName, block: &bus::Block) -> Self {
        match &block.on {
            WaitsOn::Something => Self::Something,
            WaitsOn::Operator => match bus.awaiting(repo, block.at) {
                Awaiting::Held(awaited) => Self::Held { awaited },
                Awaiting::PutOff { awaited, .. } => Self::PutOff { awaited },
                Awaiting::Answered { .. } => Self::Answered,
                Awaiting::Unasked => Self::Unasked,
            },
            WaitsOn::Repo(repo) => Self::Repo { repo: repo.clone() },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NowDoing {
    pub text: String,
    /// How many whole minutes ago it was said.
    pub minutes: i64,
    /// Whether it is proven that a session of the repo said it.
    pub proven: bool,
}

/// The most issues that a deck shows in its header.
pub const MOST_ON_ISSUES: usize = 4;

/// An issue that is worked on, or marked so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnIssue {
    pub number: IssueNumber,
    /// From its card; `None` while the repo's issues can't be read.
    pub title: Option<String>,
    /// Who works on it, when more than one session or subagent of the repo names an issue:
    /// "session " and the start of its id, or "agent " and the subagent's id.
    pub by: Vec<String>,
    /// Marked as doing in the repo's issues, while no session or subagent names it.
    pub stale: bool,
}

/// Whether a session of a repo runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Presence {
    /// Ludwig's run of it runs, or Claude Code lists a session of it that runs.
    Runs,
    None,
    /// Neither can be told.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Issues {
    None {
        why: String,
    },
    /// Before the first look.
    Unread,
    /// Names the file; no cards.
    Bad {
        problem: String,
    },
    /// Its issues that aren't done: doing, handed, next, waiting; then by number.
    Read {
        cards: Vec<Card>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub number: IssueNumber,
    pub title: String,
    /// The issue file's text after its title, trimmed; Markdown, not rendered.
    pub body: String,
    pub stage: Stage,
    /// Its open questions and documents, put off or not.
    pub for_you: usize,
    /// Repos with an unanswered question from this repo about it.
    pub waits_for: Vec<RepoName>,
    /// The repo's block, as its deck shows it, if the block is about it.
    pub blocked: Option<Blocked>,
    /// The issues it waits for, as its `needs:` lists them.
    pub needs: Vec<Need>,
    /// The issues, not done, of the listed repos that wait for it.
    pub holds_up: Vec<HeldUp>,
    /// Whether it waits for itself, through issues that aren't done.
    pub cycle: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Stage {
    /// Marked as being worked on; stale while no session or subagent of the repo says it
    /// works on it.
    Doing { session: Presence, stale: bool },
    /// Handed to the repo in this message, which has no reply yet.
    Handed { message: MessageId, taken: bool },
    /// Open, and all it waits for is done.
    Next,
    /// Open, and waits for an issue that isn't done or isn't known.
    Waiting,
}

impl Stage {
    /// Where its cards go in a deck: work in hand first, then what is next.
    fn rank(&self) -> u8 {
        match self {
            Stage::Doing { .. } => 0,
            Stage::Handed { .. } => 1,
            Stage::Next => 2,
            Stage::Waiting => 3,
        }
    }
}

/// What is known, for the decks.
pub struct Sources<'a> {
    pub bus: &'a Bus,
    pub runs: &'a Runs,
    pub activities: &'a Activities,
    pub shelves: &'a Shelves,
    /// The free space on the disks, and what the repos take of it.
    pub disks: &'a crate::disks::Disks,
    /// What the listed repos have to push.
    pub pushes: &'a crate::pushes::Pushes,
    pub calls: &'a Calls,
    /// Whether the sessions that Ludwig started still hear it.
    pub checks: &'a Checks,
    pub progress: &'a Progress,
    /// What each repo does, from the last fold.
    pub nows: &'a Nows,
    pub devices: &'a devices::Devices,
    pub errands: &'a crate::errands::Errands,
    pub drafts: &'a crate::Drafts,
    /// What is wrong with the page's door on the network now.
    pub network: Option<&'a str>,
    pub now: DateTime<Utc>,
}

impl Sources<'_> {
    /// The repo's block, which ends with the run whose session said it.
    pub fn block_of(&self, repo: &RepoName) -> Option<&bus::Block> {
        let block = self.bus.block_of(repo);
        block.filter(|block| !self.runs.ended_after(repo, block.at))
    }

    /// Whether a session goes on with what it said it does: not once Claude Code shows it
    /// idle at a look that began after it said it, or ended, or its run ended after it said
    /// it; and not after [`UNHEARD`] without a word from it, unless it is proven.
    pub fn goes_on(&self, key: &progress::Key, said: &progress::Said) -> bool {
        let idle = self
            .activities
            .idle_since(&key.1, self.bus, self.runs)
            .is_some_and(|at| at > said.at);
        !idle && self.lives(key, said.at, said.proven)
    }

    /// Whether a session or subagent still works on the issue it named: not once the repo's
    /// issues, as last read, have it done or don't have it, nor once the session ended or
    /// its run did, nor after [`UNHEARD`] without a word from it unless it is proven. Idle
    /// is no end.
    pub fn still_on(&self, (key, _): &progress::Who, named: &progress::Named) -> bool {
        let open = match self.shelves.of(&key.0) {
            Some(Some(Shelf::Read(issues))) => issues
                .iter()
                .any(|issue| issue.number == named.issue && !issue.status.is_closed()),
            _ => true,
        };
        open && self.lives(key, named.at, named.proven)
    }

    /// Whether the session that said something `at` this time is still there.
    fn lives(&self, (repo, id): &progress::Key, at: DateTime<Utc>, proven: bool) -> bool {
        let activity = self.activities.activity(id, self.bus, self.runs);
        let heard = [
            Some(at),
            self.bus.last_seen(id),
            self.progress.polled(&(repo.clone(), id.clone())),
        ];
        let heard = heard.into_iter().flatten().max().unwrap_or(at);
        let unheard = !proven && self.now - heard > UNHEARD;
        activity != Activity::Ended && !unheard && !self.runs.ended_after(repo, at)
    }

    /// Who of the repo works on which issue, as the issue numbers and labels of who.
    fn named_of(&self, repo: &RepoName) -> Vec<(IssueNumber, DateTime<Utc>, String)> {
        let naming = self.progress.naming(repo);
        let naming = naming.filter(|(who, named)| self.still_on(who, named));
        let label = |((_, session), agent): &progress::Who| match agent {
            Some(agent) => format!("agent {agent}"),
            None => {
                let id = String::from(session.clone());
                format!("session {}", id.chars().take(8).collect::<String>())
            }
        };
        let named = naming.map(|(who, named)| (named.issue, named.at, label(who)));
        named.collect()
    }

    /// What of the repo's deck a reply to Ludwig's check is held against: the issues its deck
    /// shows it on, its block, and what waits for it.
    pub fn stands_of(&self, repo: &RepoName) -> crate::checks::Stands {
        let named = self.named_of(repo);
        let stale = |number: IssueNumber| !named.iter().any(|(named, ..)| *named == number);
        let doing = on_issues(self.shelves.of(repo), &named, stale);
        crate::checks::Stands {
            doing: doing.into_iter().map(|issue| issue.number).collect(),
            block: self.block_of(repo).map(|block| block.on.clone()),
            owes: self.bus.owed_by(repo),
        }
    }

    /// What a session of the repo does now.
    fn doing_of(&self, repo: &RepoName) -> Option<NowDoing> {
        let goes_on = |key: &_, said: &_| self.goes_on(key, said);
        let said = self.progress.of(repo, goes_on)?;
        Some(NowDoing {
            text: said.text.clone(),
            minutes: (self.now - said.at).num_minutes().max(0),
            proven: said.proven,
        })
    }
}

/// The listed repos in the operator's order, then the others heard from.
pub fn decks<Z: TimeZone>(sources: &Sources, zone: &Z) -> Vec<Deck>
where
    Z::Offset: Display,
{
    let graph = Graph::of(sources.shelves);
    repos(sources)
        .into_iter()
        .map(|repo| deck(sources, &graph, repo, zone))
        .collect()
}

/// The repos that have decks: the listed ones in the operator's order, then the others.
pub fn repos<'a>(sources: &Sources<'a>) -> Vec<&'a RepoName> {
    let listed: Vec<_> = sources.shelves.repos().collect();
    let others = sources.bus.repos().filter(|repo| !listed.contains(repo));
    listed.iter().copied().chain(others).collect()
}

fn deck<Z: TimeZone>(sources: &Sources, graph: &Graph, repo: &RepoName, zone: &Z) -> Deck
where
    Z::Offset: Display,
{
    let Sources {
        bus, calls, now, ..
    } = sources;
    let session = presence(sources, repo);
    let threads = bus.threads(repo);
    let asking = calls.asking(repo, *now).into_iter();
    let blocked = sources.block_of(repo).map(|block| Blocked {
        reason: block.reason.clone(),
        at: show_time(block.at, zone),
        issue: block.issue,
        proven: block.proven,
        waits: Waits::of(bus, repo, block),
    });
    let shelf = sources.shelves.of(repo);
    let named = sources.named_of(repo);
    let stale = |number: IssueNumber| !named.iter().any(|(named, ..)| *named == number);
    let goals = match sources.shelves.goals_of(repo) {
        None => Goals::None {
            why: "not on the list".into(),
        },
        Some(None) => Goals::Unread,
        Some(Some(goals)) => goals.clone(),
    };
    let issues = match shelf {
        None => Issues::None {
            why: "not on the list".into(),
        },
        Some(None) => Issues::Unread,
        Some(Some(Shelf::NoDir)) => Issues::None {
            why: "no issues directory".into(),
        },
        Some(Some(Shelf::Bad(problem))) => Issues::Bad {
            problem: problem.clone(),
        },
        Some(Some(Shelf::Read(issues))) => {
            let mut cards: Vec<_> = issues
                .iter()
                .filter_map(|issue| {
                    let stale = stale(issue.number);
                    card(
                        repo,
                        issue,
                        graph,
                        &threads,
                        (session, stale),
                        blocked.as_ref(),
                    )
                })
                .collect();
            cards.sort_by_key(|card| (card.stage.rank(), card.number));
            Issues::Read { cards }
        }
    };
    let stage_of = |number| match &issues {
        Issues::Read { cards } => cards.iter().find(|card| card.number == number),
        _ => None,
    };
    let roadmap = match sources.shelves.roadmap_of(repo) {
        None => Roadmap::None {
            why: "not on the list".into(),
        },
        Some(None) => Roadmap::Unread,
        Some(Some(roadmap)) => roadmap.staged(|n| stage_of(n).map(|card| card.stage.clone())),
    };
    let on_issues = on_issues(shelf, &named, stale);
    let more_on_issues = on_issues.len().saturating_sub(MOST_ON_ISSUES);
    Deck {
        repo: repo.clone(),
        color: sources.runs.colors.get(repo).copied(),
        session,
        now: Now {
            doing: sources.nows.of(repo, zone, *now),
            questions: threads.questions,
        },
        last_seen: bus.last_heard(repo).map(|at| show_time(at, zone)),
        listening: calls.listening(repo, *now),
        not_responding: sources.checks.shown(repo, bus.last_restart(repo), zone),
        asking: asking.filter(|item| bus.is_open_question(*item)).collect(),
        // A push of its that waits for the operator is for him too.
        for_you: threads.for_you + sources.pushes.waiting_of(repo, &sources.runs.colors).len(),
        untaken: threads.untaken,
        doing: sources.doing_of(repo),
        on_issues: on_issues.into_iter().take(MOST_ON_ISSUES).collect(),
        more_on_issues,
        ssh: ssh_hosts(sources, repo),
        runs: sources.errands.recent(repo, zone, *now),
        to_push: sources.pushes.of(repo),
        blocked,
        issues,
        goals,
        roadmap,
    }
}

/// One per distinct issue that is named, the latest named first, with who when more than
/// one names an issue; then those marked as doing that nobody names, by number.
fn on_issues(
    shelf: Option<Option<&Shelf>>,
    named: &[(IssueNumber, DateTime<Utc>, String)],
    stale: impl Fn(IssueNumber) -> bool,
) -> Vec<OnIssue> {
    let issues = match shelf {
        Some(Some(Shelf::Read(issues))) => issues.as_slice(),
        _ => &[],
    };
    let title = |number| {
        let issue = issues.iter().find(|issue| issue.number == number);
        issue.map(|issue| issue.title.clone())
    };
    let mut latest: Vec<_> = named.iter().collect();
    latest.sort_by_key(|(number, at, _)| (std::cmp::Reverse(*at), *number));
    let mut numbers: Vec<IssueNumber> = Vec::new();
    for (number, ..) in &latest {
        if !numbers.contains(number) {
            numbers.push(*number);
        }
    }
    let several = named.len() >= 2;
    let by = |number| {
        let of = latest.iter().filter(|(of, ..)| *of == number);
        of.filter(|_| several)
            .map(|(.., who)| who.clone())
            .collect()
    };
    let mut shown: Vec<OnIssue> = numbers
        .into_iter()
        .map(|number| OnIssue {
            number,
            title: title(number),
            by: by(number),
            stale: false,
        })
        .collect();
    let doing = issues.iter().filter(|issue| issue.status == Status::Doing);
    let stale = doing.filter(|issue| stale(issue.number));
    let stale = stale.map(|issue| OnIssue {
        number: issue.number,
        title: Some(issue.title.clone()),
        by: Vec::new(),
        stale: true,
    });
    shown.extend(stale);
    shown
}

/// As the operator's list has them now.
fn ssh_hosts(sources: &Sources, repo: &RepoName) -> Vec<String> {
    let known = sources.runs.known.iter().find(|known| known.name == *repo);
    let listed = known.and_then(|known| known.listed.as_ref());
    let keys = listed.into_iter().flat_map(|repo| &repo.ssh);
    let hosts = keys.flat_map(|ssh| &ssh.hosts);
    hosts.map(ToString::to_string).collect()
}

/// `None` for one that is done or dropped.
fn card(
    repo: &RepoName,
    issue: &Issue,
    graph: &Graph,
    threads: &bus::Threads,
    (session, stale): (Presence, bool),
    block: Option<&Blocked>,
) -> Option<Card> {
    let thread = threads
        .issues
        .get(&issue.number)
        .cloned()
        .unwrap_or_default();
    let stage = match (&issue.status, thread.asked) {
        (Status::Done | Status::Dropped { .. }, _) => return None,
        (Status::Doing, _) => Stage::Doing { session, stale },
        (Status::Open, Some((message, taken))) => Stage::Handed { message, taken },
        (Status::Open, None) if graph.ready(repo, issue.number) => Stage::Next,
        (Status::Open, None) => Stage::Waiting,
    };
    Some(Card {
        number: issue.number,
        title: issue.title.clone(),
        body: issue.body.clone(),
        stage,
        for_you: thread.for_you,
        waits_for: thread.waits_for.into_iter().collect(),
        blocked: block
            .filter(|block| block.issue == Some(issue.number))
            .cloned(),
        needs: graph.needs(repo, issue.number).to_vec(),
        holds_up: graph.holds_up(repo, issue.number).to_vec(),
        cycle: graph.in_cycle(repo, issue.number),
    })
}

/// Ludwig's run first, then what Claude Code lists. A session that Claude Code lists runs
/// even while what Ludwig runs can't be told; that no session runs can't be told then.
pub fn presence(sources: &Sources, repo: &RepoName) -> Presence {
    let run = sources.runs.run_of(repo);
    if let Ok(Some(Run::Running { .. })) = run {
        return Presence::Runs;
    }
    match (
        sources.activities.runs_in(repo, sources.bus, sources.runs),
        run,
    ) {
        (Some(true), _) => Presence::Runs,
        (None, _) | (_, Err(Stale)) => Presence::Unknown,
        (Some(false), Ok(_)) => Presence::None,
    }
}
