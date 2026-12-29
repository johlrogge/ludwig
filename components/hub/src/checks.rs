//! Whether the sessions that Ludwig started still hear it. One that works without a hook
//! for long, or leaves a message to its repo untaken, gets a message from Ludwig itself that
//! wants a reply; one that doesn't take that in time is not responding, and is restarted
//! with its conversation, at most once an hour. The reply word is held against the repo's
//! deck, and one that doesn't fit is asked again, then told to the coordinator. Never a
//! fact: the messages are, and so are the restarts, the steps with a check's reply and the
//! news of a block told to the coordinator, which the bus folds; the rest begins again when
//! the daemon restarts.

use std::collections::BTreeMap;
use std::fmt::Display;

use bus::view::show_time;
use bus::{Awaiting, BlockNews, Ended, MessageId, OtherWord, RepoName, Said, WaitsOn};
use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use issue::IssueNumber;

use crate::runs::Stale;
use runner::RunId;
use serde::Serialize;

/// How long a repo may work with no hook before Ludwig checks that it hears.
pub const SILENT: TimeDelta = TimeDelta::minutes(30);

/// How long a message to a repo may stay untaken before Ludwig checks.
pub const UNTAKEN: TimeDelta = TimeDelta::minutes(15);

/// How long a repo has to take Ludwig's check before it is not responding.
pub const ANSWER: TimeDelta = TimeDelta::minutes(10);

/// The least time between two restarts of a repo that Ludwig makes by itself.
pub const RESTARTS: TimeDelta = TimeDelta::hours(1);

/// What Ludwig asks a repo that may not hear it.
pub fn ping(id: MessageId) -> String {
    format!(
        "Ludwig checks that you hear it. First make your issues true: what you work on is \
         doing, what waits names its needs, and if you can't go on, run `ludwig blocked`, with \
         `--on` what you wait on. Then reply with one word, what your repo does: `ludwig reply \
         {id} working`, `ludwig reply {id} blocked` or `ludwig reply {id} idle`."
    )
}

/// What a repo is doing now, as the checks need it.
pub struct Seen<'a> {
    pub run: RunId,
    /// When the run started.
    pub since: DateTime<Utc>,
    /// Whether its deck says it works.
    pub working: bool,
    /// The latest report of its hooks during the run.
    pub heard: Option<DateTime<Utc>>,
    /// When the oldest message to it that is untaken was sent.
    pub untaken: Option<DateTime<Utc>>,
    /// Ludwig's latest restart of it, as the facts have it.
    pub restart: Option<&'a bus::Restart>,
    /// Whether the operator has its session open in a terminal: then it is never
    /// restarted, nor while that can't be told.
    pub joined: Joined,
}

/// Whether the operator has a repo's session open in a terminal now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Joined {
    No,
    Yes,
    /// Why it can't be told.
    CannotTell(String),
}

impl Joined {
    pub fn of(joined: Result<bool, runner::UnitsError>) -> Self {
        match joined {
            Ok(false) => Joined::No,
            Ok(true) => Joined::Yes,
            Err(error) => Joined::CannotTell(error.to_string()),
        }
    }
}

/// What Ludwig does about a repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Check that it hears.
    Ping,
    /// It didn't take the check in time: tell the coordinator, and restart this run unless
    /// one was restarted less than [`RESTARTS`] ago, or the operator has it open.
    NotResponding { ping: MessageId, decided: Decided },
}

/// What Ludwig decided about a repo that is not responding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decided {
    Restart(RunId),
    /// It restarted it less than [`RESTARTS`] ago.
    NotAgain,
    /// The operator has it open in a terminal.
    Joined,
    /// Whether the operator has it open can't be told, and why.
    CannotTell(String),
}

/// What is known of the checks of each repo that Ludwig runs.
pub struct Checks {
    /// When the daemon began to see: silence before that tells nothing.
    opened: DateTime<Utc>,
    of: BTreeMap<RepoName, Check>,
    /// The latest check of each repo: silence before it was checked.
    pinged: BTreeMap<RepoName, DateTime<Utc>>,
}

/// A check that wasn't taken yet.
struct Check {
    run: RunId,
    ping: MessageId,
    at: DateTime<Utc>,
    /// Since when it is not responding, and what Ludwig decided then.
    unanswered: Option<(DateTime<Utc>, Decision)>,
}

/// How a restart goes is the bus's to fold, from the facts.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Decision {
    Restart,
    /// Not again: the last one was then.
    NotAgain(DateTime<Utc>),
    /// Not while the operator has it open in a terminal.
    Joined,
    /// Not while it can't be told whether he has, and why.
    CannotTell(String),
}

impl Check {
    /// The restart that it decided on, as the facts have it.
    fn restart<'a>(&self, latest: Option<&'a bus::Restart>) -> Option<&'a bus::Restart> {
        let (since, Decision::Restart) = self.unanswered.as_ref()? else {
            return None;
        };
        latest.filter(|restart| restart.at >= *since)
    }

    /// Whether it still tells of the repo: a check that was taken, or of a run that no
    /// longer runs, doesn't; a restart tells until a session of the new run is heard from,
    /// or for [`ANSWER`], and one that the operator overruled doesn't.
    fn goes_on(&self, seen: &Seen, taken: bool, now: DateTime<Utc>) -> bool {
        let decided = self.unanswered.as_ref().map(|(_, decision)| decision);
        let restart = self.restart(seen.restart).map(|restart| &restart.ended);
        match (decided, restart) {
            (Some(Decision::Restart), Some(None)) => true,
            (Some(Decision::Restart), Some(Some((at, Ended::Started)))) => {
                let heard = seen.heard.is_some_and(|heard| heard > *at);
                !taken && !heard && now - *at < ANSWER
            }
            (Some(Decision::Restart), Some(Some((_, Ended::Failed(_))))) | (_, None) => {
                !taken && self.run == seen.run
            }
            (Some(Decision::Restart), Some(Some((_, Ended::Overruled)))) | (_, Some(_)) => false,
        }
    }

    /// Whether a restart was decided on and is still to be made: not one that was made,
    /// and not while the last one is less than [`RESTARTS`] ago or the operator may have
    /// the session open.
    fn waits(&self, seen: &Seen, now: DateTime<Utc>) -> bool {
        let made = self
            .restart(seen.restart)
            .is_some_and(|restart| !matches!(restart.ended, Some((_, Ended::Failed(_)))));
        let recent = seen.restart.is_some_and(|last| now - last.at < RESTARTS);
        !made && !recent && seen.joined == Joined::No
    }
}

/// A repo that didn't take Ludwig's check in time, as its deck shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotResponding {
    /// Since when, ready to show.
    pub since: String,
    /// Ludwig's message that it didn't take.
    pub ping: MessageId,
    pub restart: RestartShown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum RestartShown {
    Restarting,
    /// With its conversation, at this time, ready to show.
    Restarted {
        at: String,
    },
    Failed {
        why: String,
    },
    /// Not again, as the last restart was less than an hour before, at this time.
    NotAgain {
        last: String,
    },
    /// Not while the operator has it open in a terminal.
    Joined,
    /// Not while it can't be told whether he has.
    CannotTell {
        why: String,
    },
}

impl Checks {
    pub fn new(opened: DateTime<Utc>) -> Self {
        Self {
            opened,
            of: BTreeMap::new(),
            pinged: BTreeMap::new(),
        }
    }

    /// What to do about a repo whose run Ludwig started and that runs, given what it does,
    /// at `now`; `taken` tells whether a message was taken. Only a run that runs is ever
    /// restarted.
    pub fn step(
        &mut self,
        repo: &RepoName,
        seen: &Seen,
        taken: impl Fn(MessageId) -> bool,
        now: DateTime<Utc>,
    ) -> Option<Step> {
        let goes_on = self.of.get(repo).map(|check| {
            let taken = taken(check.ping);
            check.goes_on(seen, taken, now)
        });
        match goes_on {
            Some(true) => return self.decide(repo, seen, now),
            Some(false) => {
                self.of.remove(repo);
            }
            None => {}
        }
        let base = [
            Some(seen.since),
            Some(self.opened),
            self.pinged.get(repo).copied(),
        ];
        let base = base.into_iter().flatten().max().unwrap_or(seen.since);
        let silent = seen.heard.map_or(base, |heard| heard.max(base));
        let quiet = seen.working && now - silent >= SILENT;
        let untaken = seen.untaken.is_some_and(|at| now - at.max(base) >= UNTAKEN);
        (quiet || untaken).then_some(Step::Ping)
    }

    /// A check that goes on is not responding once [`ANSWER`] has passed; then Ludwig
    /// decides, and again while a restart waits.
    fn decide(&mut self, repo: &RepoName, seen: &Seen, now: DateTime<Utc>) -> Option<Step> {
        let check = self.of.get_mut(repo)?;
        let since = match &check.unanswered {
            None if now - check.at >= ANSWER => now,
            Some((since, _)) if check.waits(seen, now) => *since,
            None | Some(_) => return None,
        };
        let (decision, decided) = match (&seen.joined, seen.restart) {
            (Joined::Yes, _) => (Decision::Joined, Decided::Joined),
            (Joined::CannotTell(why), _) => (
                Decision::CannotTell(why.clone()),
                Decided::CannotTell(why.clone()),
            ),
            (Joined::No, Some(last)) if now - last.at < RESTARTS => {
                (Decision::NotAgain(last.at), Decided::NotAgain)
            }
            (Joined::No, _) => (Decision::Restart, Decided::Restart(check.run.clone())),
        };
        check.unanswered = Some((since, decision));
        let ping = check.ping;
        Some(Step::NotResponding { ping, decided })
    }

    /// Ludwig sent this check to the repo's run.
    pub fn pinged(&mut self, repo: &RepoName, run: RunId, ping: MessageId, now: DateTime<Utc>) {
        self.pinged.insert(repo.clone(), now);
        let check = Check {
            run,
            ping,
            at: now,
            unanswered: None,
        };
        self.of.insert(repo.clone(), check);
    }

    /// Forget the checks of the repos that don't run, but for a restart that goes on or
    /// failed, which the deck still shows; `restart` is the latest of each repo.
    pub fn keep<'a>(
        &mut self,
        running: impl Fn(&RepoName) -> bool,
        restart: impl Fn(&RepoName) -> Option<&'a bus::Restart>,
    ) {
        self.of.retain(|repo, check| {
            let ended = check.restart(restart(repo)).map(|restart| &restart.ended);
            let shown = matches!(ended, Some(None | Some((_, Ended::Failed(_)))));
            shown || running(repo)
        });
    }

    /// What the repo's deck shows, if it didn't take a check in time; `restart` is
    /// Ludwig's latest restart of it.
    pub fn shown<Z: TimeZone>(
        &self,
        repo: &RepoName,
        restart: Option<&bus::Restart>,
        zone: &Z,
    ) -> Option<NotResponding>
    where
        Z::Offset: Display,
    {
        let check = self.of.get(repo)?;
        let (since, decision) = check.unanswered.as_ref()?;
        let show = |at| show_time(at, zone);
        let restart = match decision {
            Decision::Restart => match &check.restart(restart)?.ended {
                None => RestartShown::Restarting,
                Some((at, Ended::Started)) => RestartShown::Restarted { at: show(*at) },
                Some((_, Ended::Failed(why))) => RestartShown::Failed { why: why.clone() },
                Some((_, Ended::Overruled)) => return None,
            },
            Decision::NotAgain(last) => RestartShown::NotAgain { last: show(*last) },
            Decision::Joined => RestartShown::Joined,
            Decision::CannotTell(why) => RestartShown::CannotTell { why: why.clone() },
        };
        Some(NotResponding {
            since: show(*since),
            ping: check.ping,
            restart,
        })
    }
}

/// What the coordinator hasn't heard yet of a standing block on the operator, where it
/// stands as `awaiting`: that the operator put off all it waits for after it was said, at
/// the next check; or that it still stands [`UNTAKEN`] after he answered all, as the repo
/// normally goes on once it has read the answer. Nothing while it is held, nor when the repo
/// asked nothing, as the coordinator heard of that when it was said. What it heard is a
/// fact, so a daemon that starts again doesn't tell it again.
pub fn block_news(
    block: &bus::Block,
    awaiting: &Awaiting,
    now: DateTime<Utc>,
) -> Option<BlockNews> {
    let news = match awaiting {
        Awaiting::PutOff { at, .. } if *at > block.at => BlockNews::PutOff,
        Awaiting::Answered { at } if now - *at >= UNTAKEN => BlockNews::Answered,
        Awaiting::PutOff { .. }
        | Awaiting::Answered { .. }
        | Awaiting::Held(_)
        | Awaiting::Unasked => return None,
    };
    (!block.told.contains(&news)).then_some(news)
}

/// What the coordinator is told of a repo's standing block on the operator.
// newtype: the text of a message, as for the other tellings here
pub fn block_told(repo: &RepoName, block: &bus::Block, news: BlockNews) -> String {
    let about = block
        .issue
        .map(|issue| format!(" on {issue}"))
        .unwrap_or_default();
    let news = match news {
        BlockNews::PutOff => "the operator put off what it waits on".to_owned(),
        BlockNews::Answered => format!(
            "the operator answered; still blocked after {} min",
            UNTAKEN.num_minutes()
        ),
    };
    format!("{repo} is blocked{about}: {} ({news})", block.reason)
}

/// What of a repo's deck its reply to a check is held against.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stands {
    /// Its issues that are doing: named with `ludwig doing --issue`, or marked doing.
    pub doing: Vec<IssueNumber>,
    /// What its block waits on, if a block of it stands.
    pub block: Option<WaitsOn>,
    /// The messages to it that wait for it: [`bus::Bus::owed_by`].
    pub owes: Vec<MessageId>,
}

/// How a reply to a check doesn't fit the deck.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Misfit {
    /// It took the check, and gave no reply in time.
    NoReply,
    /// It is none of the words.
    Unknown(OtherWord),
    /// Working, while no issue is doing.
    NotDoing,
    /// Blocked, while no block stands.
    NotBlocked,
    /// Blocked, on something Ludwig doesn't know: neither the operator nor a repo. Only a
    /// misfit until Ludwig asked; the coordinator heard of the block when it was said.
    WaitsOnUnknown,
    /// Idle, while this stands.
    NotIdle(Stands),
}

/// Whether Ludwig asked the repo again already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Not,
    Again,
}

/// How what the repo said fits the deck. `working` fits an issue that is doing, `blocked` a
/// block that stands, on the operator or a repo, or on something else once Ludwig asked,
/// whatever it replied then; and `idle` neither, with nothing that waits for it.
pub fn misfit(said: Option<&Said>, stands: &Stands, asked: Asked) -> Option<Misfit> {
    match (said, &stands.block, asked) {
        // Asked, it keeps its block on something: the coordinator heard of that when it was said.
        (Some(Said::Blocked | Said::Other(_)), Some(WaitsOn::Something), Asked::Again) => None,
        (None, ..) => Some(Misfit::NoReply),
        (Some(Said::Other(word)), ..) => Some(Misfit::Unknown(word.clone())),
        (Some(Said::Working), ..) => stands.doing.is_empty().then_some(Misfit::NotDoing),
        (Some(Said::Blocked), None, _) => Some(Misfit::NotBlocked),
        (Some(Said::Blocked), Some(WaitsOn::Something), Asked::Not) => Some(Misfit::WaitsOnUnknown),
        (Some(Said::Blocked), Some(_), _) => None,
        (Some(Said::Idle), ..) => {
            (*stands != Stands::default()).then(|| Misfit::NotIdle(stands.clone()))
        }
    }
}

/// What Ludwig does with a check. Every check ends in [`Settle`](Self::Settle) or
/// [`Tell`](Self::Tell), within twice [`ANSWER`] while Ludwig can tell what runs; while it
/// can't, the check waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyStep {
    /// It fits, or was made to, or the coordinator heard that it is not responding: nobody
    /// hears of it.
    Settle,
    /// Ask the repo itself, once.
    FollowUp(Misfit),
    /// Tell the coordinator, once.
    Tell(Told),
}

/// What the coordinator is told of a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told {
    /// Its session ended before it took the check.
    Untaken,
    /// What didn't fit, and why Ludwig didn't ask, or asked in vain.
    Unmade(Misfit, Unmade),
}

/// Why a misfit was not made true.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unmade {
    /// Ludwig asked again, in vain.
    Asked,
    /// The session that the check was for ended before Ludwig could ask.
    Ended,
    /// It ended before it replied to Ludwig's follow-up.
    EndedAsked,
}

/// What the run that the check was for did since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    Runs,
    Ended,
}

impl Run {
    /// From what runs for the repo now, as the last look found it, for a check sent `at`:
    /// it runs while a run that started by then runs; anything else, a newer run included,
    /// is an end. Nothing while what runs can't be told, as
    /// [`Runs::read_run_of`](crate::runs::Runs::read_run_of) has it.
    pub fn of(now: Result<Option<&runner::Run>, Stale>, at: DateTime<Utc>) -> Option<Self> {
        match now {
            Ok(Some(runner::Run::Running { since, .. })) if *since <= at => Some(Self::Runs),
            Err(Stale) => None,
            Ok(_) => Some(Self::Ended),
        }
    }
}

/// What to do with a check, from what the repo replied, to the follow-up or else to the
/// check, held against what stands now. A reply is waited for [`ANSWER`], first to the
/// check and then to the follow-up, while the run that it was for runs. A check that wasn't
/// taken in time while it runs is settled: it is not responding, which the coordinator hears
/// of. A session that ended gets no follow-up, and the coordinator hears of it at once.
pub fn reply_step(
    ping: &bus::Ping,
    stands: &Stands,
    run: Run,
    now: DateTime<Utc>,
) -> Option<ReplyStep> {
    let due = |at| now - at >= ANSWER;
    match &ping.follow_up {
        None => {
            let misfit = match (&ping.reply, ping.taken_by, due(ping.at), run) {
                (None, None, _, Run::Ended) => return Some(ReplyStep::Tell(Told::Untaken)),
                (None, _, false, Run::Runs) => return None,
                // Not responding, which the coordinator hears of.
                (None, None, true, Run::Runs) => None,
                (said, ..) => misfit(said.as_ref(), stands, Asked::Not),
            };
            Some(match (misfit, run) {
                (None, _) => ReplyStep::Settle,
                (Some(misfit), Run::Runs) => ReplyStep::FollowUp(misfit),
                (Some(misfit), Run::Ended) => ReplyStep::Tell(Told::Unmade(misfit, Unmade::Ended)),
            })
        }
        Some(follow_up) => {
            let replied = &follow_up.reply;
            let said = replied.as_ref().or(ping.reply.as_ref());
            Some(
                match (
                    misfit(said, stands, Asked::Again),
                    replied,
                    due(follow_up.at),
                    run,
                ) {
                    (_, None, false, Run::Runs) => return None,
                    (None, ..) => ReplyStep::Settle,
                    (Some(misfit), None, _, Run::Ended) => {
                        ReplyStep::Tell(Told::Unmade(misfit, Unmade::EndedAsked))
                    }
                    (Some(misfit), ..) => ReplyStep::Tell(Told::Unmade(misfit, Unmade::Asked)),
                },
            )
        }
    }
}

impl Stands {
    /// What of it keeps the repo from being idle, in these words.
    fn busy(
        &self,
        blocked: &str, // newtype: words of a message
        doing: impl Fn(String) -> String,
        owes: impl Fn(String) -> String,
    ) -> Vec<String> {
        let blocked = self.block.as_ref().map(|_| blocked.to_owned());
        let doing = (!self.doing.is_empty()).then(|| doing(joined(&self.doing)));
        let owes = (!self.owes.is_empty()).then(|| owes(joined(&self.owes)));
        [blocked, doing, owes].into_iter().flatten().collect()
    }
}

// newtype: words of a message
fn joined<T: Display>(items: &[T]) -> String {
    let items: Vec<_> = items.iter().map(ToString::to_string).collect();
    items.join(", ")
}

/// What Ludwig asks the repo, in its message `id`, when what it did with the check `ping`
/// doesn't fit.
// newtype: the text of a message, as for the other tellings here
pub fn follow_up(ping: MessageId, misfit: &Misfit, id: MessageId) -> String {
    let what = match misfit {
        Misfit::NoReply => "You took it, but didn't reply.".to_owned(),
        Misfit::Unknown(word) => format!(
            "Ludwig doesn't know `{word}`: the reply is one word, working, blocked or idle."
        ),
        Misfit::NotDoing => "You said working, but no issue of yours is doing: set the one you \
             work on to `status: doing` and run `ludwig doing --issue <N>`."
            .to_owned(),
        Misfit::NotBlocked => "You said blocked, but no block of yours stands: run `ludwig \
             blocked --on operator \"<why>\"` or `ludwig blocked --on <repo> \"<why>\"`, or \
             without `--on` if you wait on something else."
            .to_owned(),
        Misfit::WaitsOnUnknown => "You said blocked, but Ludwig doesn't know what your block \
             waits on: if it waits for the operator's answer, run `ludwig blocked --on operator \
             \"<why>\"`; if for another repo, `ludwig blocked --on <repo> \"<why>\"`; if for \
             neither, leave it as it is."
            .to_owned(),
        Misfit::NotIdle(stands) => {
            let busy = stands.busy(
                "a block of yours stands: run `ludwig unblocked` if you go on",
                |doing| {
                    format!("{doing} still doing: set it to `status: open` if you don't work on it")
                },
                |owes| {
                    format!(
                        "messages {owes} wait for you: take them with `ludwig inbox`, and reply"
                    )
                },
            );
            format!("You said idle, but {}.", busy.join("; "))
        }
    };
    format!(
        "About Ludwig's check {ping}: {what} Then reply with one word, what your repo does: \
         `ludwig reply {id} working`, `ludwig reply {id} blocked` or `ludwig reply {id} idle`."
    )
}

/// What the coordinator is told when the repo didn't make what it did with the check
/// `ping` true.
// newtype: the text of a message, as for the other tellings here
pub fn misfit_told(repo: &RepoName, ping: MessageId, told: &Told) -> String {
    let (misfit, unmade) = match told {
        Told::Untaken => {
            return format!(
                "{repo}, on Ludwig's check {ping}: its session ended before it took the check."
            );
        }
        Told::Unmade(misfit, unmade) => (misfit, unmade),
    };
    let what = match misfit {
        Misfit::NoReply => "it took it, but gave no reply".to_owned(),
        Misfit::Unknown(word) => format!("it replied `{word}`, none of working, blocked or idle"),
        Misfit::NotDoing => "it says working, but no issue of it is doing".to_owned(),
        Misfit::NotBlocked => "it says blocked, but no block of it stands".to_owned(),
        Misfit::WaitsOnUnknown => "it says blocked, and Ludwig doesn't know what on".to_owned(),
        Misfit::NotIdle(stands) => {
            let busy = stands.busy(
                "a block stands",
                |doing| format!("{doing} doing"),
                |owes| format!("messages {owes} wait for it"),
            );
            format!("it says idle, but {}", busy.join("; "))
        }
    };
    let unmade = match unmade {
        Unmade::Asked => "it didn't make that true when Ludwig asked it again",
        Unmade::Ended => "its session ended before Ludwig could ask again",
        Unmade::EndedAsked => "its session ended before it replied to Ludwig's follow-up",
    };
    format!("{repo}, on Ludwig's check {ping}: {what}; {unmade}.")
}

/// What the coordinator is told when a repo is not responding.
pub fn not_responding(repo: &RepoName, ping: MessageId, decided: &Decided) -> String {
    let what = match decided {
        Decided::Restart(_) => "Ludwig restarts its session with its conversation.",
        Decided::NotAgain => {
            "Ludwig restarted its session less than an hour ago, so it doesn't again: see to it."
        }
        Decided::CannotTell(why) => {
            return format!(
                "{repo} is not responding: it didn't take Ludwig's message {ping} within 10 \
                 minutes. Ludwig can't tell whether the operator has its session open in a \
                 terminal ({why}), so it doesn't restart it: see to it."
            );
        }
        Decided::Joined => {
            "The operator has its session open in a terminal, so Ludwig doesn't restart it: \
             see to it."
        }
    };
    format!(
        "{repo} is not responding: it didn't take Ludwig's message {ping} within 10 minutes. {what}"
    )
}

/// What the coordinator is told when the restart was done, or not.
pub fn restart_told(repo: &RepoName, outcome: &Result<(), String>) -> String {
    match outcome {
        Ok(()) => format!("Ludwig restarted the session of {repo} with its conversation."),
        Err(why) => format!("Ludwig couldn't restart the session of {repo}: {why}"),
    }
}
