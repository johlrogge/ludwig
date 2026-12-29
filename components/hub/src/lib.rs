//! The one owner of the [`Bus`], its log and its files. A change is stored first, then
//! folded in, then shown to every subscriber.
//!
//! The hub also shows what the [`Runner`] runs, what every session does, and the issues and
//! goals of the listed repos. That is never stored: systemd, Claude Code and the repos'
//! files know it, and [`Hub::refresh`], [`Hub::refresh_sessions`] and [`Hub::refresh_issues`] look
//! again.

mod calls;
mod checks;
mod colors;
mod decks;
mod disks;
mod drafts;
mod errands;
mod goal_tree;
mod graph;
mod held;
mod issues;
mod now;
mod progress;
mod pushes;
mod roadmap_tree;
mod run;
mod runs;
mod sessions;
mod store;
mod view;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ::sessions::{Doing, Missed, Reported, SessionsError, Watch};
use attachment::{Attachment, File, FileKind, Unfit};
use bus::{
    Answer, Ask, Bus, CheckStep, Door, Fact, Filled, Incoming, MessageId, Once, PartNo, Refusal,
    RepoName, SendKey, Sender, SessionId, Speaker, WaitsOn,
};
use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use devices::{
    Code, DeviceId, DeviceName, Devices, OsRandom, PairError, Pairing, Random, Token, UnknownDevice,
};
use fact_log::{Log, LogError};
use file_store::{FileStore, FileStoreError};
use goals::GoalFiles;
use issue::{IssueFiles, IssueNumber, Shelf};
use roadmap::RoadmapFiles;
use runner::{Conversation, Run, RunId, Runner, RunnerError, UnitsError};
use tokio::sync::{Notify, watch};

use calls::Calls;
pub use checks::{ANSWER, NotResponding, RESTARTS, RestartShown, SILENT, UNTAKEN};
use checks::{Checks, Decided, Joined, ReplyStep, Seen, Step};
pub use decks::{
    Blocked, Card, Deck, Issues, MOST_ON_ISSUES, NowDoing, OnIssue, Presence, Stage, Waits,
};
use decks::{Sources, presence};
pub use disks::{DiskView, MARGIN, Watched};
use drafts::Keeper;
pub use drafts::{Drafts, DraftsError, LARGEST_DRAFTS};
use errands::Errands;
pub use errands::{ANSWER_WITHIN, KEEP_OUTPUT, RunCard, RunDiff, RunLine, RunState};
pub use goal_tree::{
    FAILING_SHOWN, Freshness, GoalNode, Goals, LONGEST_TEXT, MOST_DEPTH, MOST_NODES, MOST_TEXT,
    Marked, NEXT_SHOWN, NextNode, Shown,
};
use graph::Graph;
pub use graph::{HeldUp, Need, NeedState};
use held::{Held, OWNER, Writing};
use issues::{Look, Shelves};
use now::Nows;
pub use now::{Now, RepoNow};
use progress::Progress;
pub use progress::{DoingError, LONGEST_DOING, OnIssueError, check_agent_id, check_doing};
pub use pushes::Push;
pub use roadmap_tree::{Heading, MOST_ISSUES, Misnamed, Roadmap, Section, Staged, Tied};
use run::Doers;
pub use run::{Job, RunError, on_a_thread};
use runs::Runs;
use sessions::Activities;
pub use sessions::{Activity, Session};
pub use store::{MemoryStore, SetAside, Store, Stores, unreadable_name};
pub use view::{DeviceView, Managed, RunView, View};

/// How long a session that was handed a message has to take it. Taking it follows at once
/// after printing it, so this only delays a message whose session died in between.
const HANDOVER: TimeDelta = TimeDelta::seconds(30);

/// The repo whose session coordinates the others: it hears of every other repo's block.
const COORDINATOR: &str = "ludwig";

/// Why a look was given up.
const OVERDUE: &str = "the look takes too long";

#[derive(Debug, thiserror::Error)]
pub enum HubError {
    #[error(transparent)]
    Refused(#[from] Refusal),
    #[error(transparent)]
    Unfit(#[from] Unfit),
    #[error(transparent)]
    Log(#[from] LogError),
    #[error(transparent)]
    Files(#[from] FileStoreError),
    #[error(transparent)]
    Runner(#[from] RunnerError),
    #[error(transparent)]
    Work(#[from] WorkError),
    #[error(transparent)]
    Doing(#[from] DoingError),
    #[error(transparent)]
    OnIssue(#[from] OnIssueError),
    #[error(transparent)]
    Pair(#[from] PairError),
    #[error(transparent)]
    Device(#[from] UnknownDevice),
    #[error(transparent)]
    Run(#[from] RunError),
    #[error(transparent)]
    Drafts(#[from] DraftsError),
}

/// Why a session that Ludwig stopped, to start it again, was not started.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
enum RestartError {
    #[error("it was asked to stop, but still ran after {0:?}; it wasn't started again")]
    StillRuns(std::time::Duration),
    #[error("it was stopped, but left {0} behind for {1:?}; it wasn't started again")]
    LeftBehind(String, std::time::Duration),
}

/// How long a restart waits for the session to end, and how often it looks meanwhile.
const RESTART_WAIT: std::time::Duration = std::time::Duration::from_secs(60);
const RESTART_POLL: std::time::Duration = std::time::Duration::from_millis(200);

/// How soon a run must fail after it began for it to have failed at once: then it never
/// got going, and doing the same again won't help.
pub const AT_ONCE: TimeDelta = TimeDelta::seconds(60);

/// Whether a run that failed `at` went on with the latest conversation and failed at once.
fn continue_failed(at: Option<DateTime<Utc>>, begun: Option<runner::Begun>) -> bool {
    let begun = begun.filter(|begun| begun.conversation == Conversation::Latest);
    at.zip(begun)
        .is_some_and(|(at, begun)| at - begun.at < AT_ONCE)
}

/// How old a restart that a daemon was cut off in may be for the next daemon to end it.
const CUT_OFF: TimeDelta = TimeDelta::minutes(10);

/// Why an issue was not handed to its repo.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WorkError {
    #[error("{0} is not on the list of repos that Ludwig starts sessions for")]
    NotListed(RepoName),
    #[error("{repo} has no issue {issue} that can be read now")]
    UnknownIssue { repo: RepoName, issue: IssueNumber },
    #[error("{issue} of {repo} is {status}, not open")]
    NotOpen {
        repo: RepoName,
        issue: IssueNumber,
        status: issue::Status,
    },
    #[error("{issue} of {repo} was handed over in {message}, which has no reply yet")]
    Handed {
        repo: RepoName,
        issue: IssueNumber,
        message: MessageId,
    },
    #[error("it can't be told now whether a session of {0} runs")]
    CannotTell(RepoName),
}

/// Where the files of the listed repos are read from, all in the same look: their issues,
/// the goals in their tests and their roadmaps.
pub struct Files {
    pub issues: Box<dyn IssueFiles>,
    pub goals: Box<dyn GoalFiles>,
    pub roadmap: Box<dyn RoadmapFiles>,
}

impl Files {
    /// Each repo's own, on disk.
    pub fn on_disk() -> Self {
        Self {
            issues: Box::new(issue::DirFiles),
            goals: Box::new(goals::DirFiles),
            roadmap: Box::new(roadmap::DirFiles),
        }
    }

    /// These issues, and neither goals nor roadmaps until [`Self::with_goals`] and
    /// [`Self::with_roadmap`] say so: for tests.
    pub fn memory(issues: issue::MemoryFiles) -> Self {
        Self {
            issues: Box::new(issues),
            goals: Box::new(goals::MemoryFiles::default()),
            roadmap: Box::new(roadmap::MemoryFiles::default()),
        }
    }

    pub fn with_goals(self, goals: impl GoalFiles + 'static) -> Self {
        let goals = Box::new(goals);
        Self { goals, ..self }
    }

    pub fn with_roadmap(self, roadmap: impl RoadmapFiles + 'static) -> Self {
        let roadmap = Box::new(roadmap);
        Self { roadmap, ..self }
    }
}

/// A handle; clones share the same state. Recording writes to disk, and the runner calls
/// other programs, so async code calls those methods on a blocking thread.
#[derive(Clone)]
pub struct Hub(Arc<Shared>);

struct Shared {
    owner: Mutex<Owner>,
    /// Held by whoever records facts, outside the owner's lock: see [`Writing`].
    log: Mutex<Box<dyn Log>>,
    /// Outside the owner's lock: asking systemd takes a while, and nothing else has to
    /// wait for it.
    runner: Runner,
    /// Held while looking at what runs, so that an older look never replaces a newer one.
    looking: Mutex<()>,
    /// Outside the owner's lock too, for the same reason.
    watch: Watch,
    looking_at_sessions: Mutex<()>,
    /// Outside the owner's lock too: a disk may take its time.
    repo_files: Files,
    looking_at_issues: Mutex<()>,
    /// Outside the owner's lock too: a walk through a big repo takes seconds.
    disks: Box<dyn disk::Disks>,
    /// Held while looking at the free space, and while measuring the repos: never two
    /// walks at once.
    measuring_space: Mutex<()>,
    measuring_sizes: Mutex<()>,
    /// Outside the owner's lock too: git takes its time.
    refs: Box<dyn ::pushes::Refs>,
    looking_at_pushes: Mutex<()>,
    /// Ends the measuring that goes on, when it is given up.
    sizes_stop: Mutex<disk::Stop>,
    /// Tells every look that waits of a new subscriber.
    visits: Notify,
    /// What runs the commands that sessions ask for, and fetches their secrets: outside
    /// the owner's lock, since a run takes its time.
    doers: Doers,
    /// Where the drafts are kept: outside the owner's lock too, for the disk.
    keeper: Mutex<Keeper>,
    /// How a restart waits before it looks again.
    pause: fn(std::time::Duration),
}

/// Which looks count: those that began since the last time that one was given up.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Turn(u64);

impl Turn {
    fn give_up(&mut self) {
        self.0 += 1;
    }
}

type Show = dyn Fn(&Sources) -> View + Send;

struct Owner {
    bus: Bus,
    files: Arc<FileStore>,
    now: Box<dyn Fn() -> DateTime<Utc> + Send>,
    show: Box<Show>,
    runs: Runs,
    runs_turn: Turn,
    activities: Activities,
    sessions_turn: Turn,
    shelves: Shelves,
    issues_turn: Turn,
    disks: disks::Disks,
    space_turn: Turn,
    sizes_turn: Turn,
    pushes: pushes::Pushes,
    pushes_turn: Turn,
    calls: Calls,
    checks: Checks,
    progress: Progress,
    nows: Nows,
    devices: Devices,
    errands: Errands,
    /// What is wrong with the page's door on the network now.
    network: Option<String>,
    /// The pairing code that can be used now. Never in the view, never stored.
    pairing: Pairing,
    /// Where device keys come from.
    random: Box<dyn Random>,
    /// What the operator wrote in the boxes of questions but didn't submit.
    drafts: Drafts,
    /// The messages that were handed to a session that hasn't taken them yet: to which,
    /// and when. Not a fact: after a restart a message may be handed out twice, but never
    /// lost.
    handed_out: BTreeMap<MessageId, (SessionId, DateTime<Utc>)>,
    /// `None` once closed.
    views: Option<watch::Sender<Arc<View>>>,
}

impl Hub {
    /// Pick up where `log` left off; `files` has the files it refers to. `now` is
    /// the clock; the view shows times in `zone`. It shows what `runner` runs from the
    /// first [look](Self::refresh), what `watch` sees from the first look
    /// [there](Self::refresh_sessions), the issues of the listed repos in `issues` from the
    /// first look [there](Self::refresh_issues), their goals and roadmaps in the same look
    /// from `repo_files` too, and `problems` always. What is kept across restarts is kept in `stores`; what they
    /// can't read is set aside, with a problem that says so.
    #[expect(clippy::too_many_arguments, reason = "each is a source of its own")]
    pub fn open<Z>(
        log: impl Log + 'static,
        files: FileStore,
        now: impl Fn() -> DateTime<Utc> + Send + 'static,
        zone: Z,
        runner: Runner,
        watch: Watch,
        repo_files: Files,
        stores: Stores,
        mut problems: Vec<String>,
    ) -> Result<Self, LogError>
    where
        Z: TimeZone + Send + 'static,
        Z::Offset: std::fmt::Display,
    {
        let facts = log.read()?;
        let mut devices = Devices::default();
        facts
            .iter()
            .filter_map(bus::device_fact)
            .for_each(|fact| devices.apply(fact));
        let errands = Errands::replay(&facts, now());
        let (drafts, keeper, problem) = Drafts::open(stores.drafts, now());
        problems.extend(problem);
        let (colors, problem) = colors::give(&runner, &*stores.colors, now());
        let opened = now();
        problems.extend(problem);
        let mut owner = Owner {
            bus: Bus::replay(facts),
            files: Arc::new(files),
            now: Box::new(now),
            show: Box::new(move |sources: &Sources| View::of(sources, &zone)),
            runs: Runs::new(&runner, problems, colors),
            runs_turn: Turn::default(),
            activities: Activities::default(),
            sessions_turn: Turn::default(),
            shelves: Shelves::new(&runner),
            issues_turn: Turn::default(),
            disks: disks::Disks::default(),
            space_turn: Turn::default(),
            sizes_turn: Turn::default(),
            pushes: pushes::Pushes::default(),
            pushes_turn: Turn::default(),
            calls: Calls::default(),
            checks: Checks::new(opened),
            progress: Progress::default(),
            nows: Nows::default(),
            devices,
            errands,
            network: None,
            pairing: Pairing::new(OsRandom),
            random: Box::new(OsRandom),
            drafts,
            handed_out: BTreeMap::new(),
            views: None,
        };
        owner.fold_now();
        let first = (owner.show)(&owner.sources());
        owner.views = Some(watch::Sender::new(Arc::new(first)));
        Ok(Self(Arc::new(Shared {
            owner: Mutex::new(owner),
            log: Mutex::new(Box::new(log)),
            runner,
            looking: Mutex::new(()),
            watch,
            looking_at_sessions: Mutex::new(()),
            repo_files,
            looking_at_issues: Mutex::new(()),
            disks: Box::new(disk::MemoryDisks::default()),
            measuring_space: Mutex::new(()),
            measuring_sizes: Mutex::new(()),
            refs: Box::new(::pushes::MemoryRefs::default()),
            looking_at_pushes: Mutex::new(()),
            sizes_stop: Mutex::default(),
            visits: Notify::new(),
            doers: Doers::default(),
            keeper: Mutex::new(keeper),
            pause: std::thread::sleep,
        })))
    }

    /// Look at what runs, and show it if that is something new. This and the methods below
    /// wait for systemd, and for each other. Nothing else waits for them.
    pub fn refresh(&self) {
        let _looking = self.0.looking.lock().expect("a look at what runs panicked");
        let (turn, began) = {
            let owner = self.owner();
            (owner.runs_turn, (owner.now)())
        };
        let look = self.0.runner.list();
        let mut owner = self.owner();
        if owner.runs_turn == turn {
            owner.runs.take_in(look, began);
            owner.keep_progress();
            owner.publish();
        }
    }

    /// The look at what runs takes too long: from now on what was last known is stale, and
    /// what that look still finds is too old to count.
    pub fn give_up_refresh(&self) {
        let mut owner = self.owner();
        owner.runs_turn.give_up();
        let error = format!("cannot tell what Ludwig runs: {OVERDUE}");
        let now = (owner.now)();
        owner.runs.take_in(Err(UnitsError(error)), now);
        owner.publish();
    }

    /// Look at what every session does, and show it if that is something new. This waits for
    /// Claude Code, and nothing else waits for it.
    pub fn refresh_sessions(&self) {
        let looking = &self.0.looking_at_sessions;
        let _looking = looking.lock().expect("a look at the sessions panicked");
        let (turn, began) = {
            let owner = self.owner();
            (owner.sessions_turn, (owner.now)())
        };
        let look = self.0.watch.look();
        let mut owner = self.owner();
        if owner.sessions_turn == turn {
            owner.activities.take_in(look, began);
            owner.keep_progress();
            owner.publish();
        }
    }

    /// The same as [`Self::give_up_refresh`], for the look at the sessions.
    pub fn give_up_refresh_sessions(&self) {
        let mut owner = self.owner();
        owner.sessions_turn.give_up();
        let now = (owner.now)();
        let error = SessionsError(OVERDUE.to_owned());
        owner.activities.take_in(Err(error), now);
        owner.publish();
    }

    /// Read the issues, goals and roadmap of every listed repo, and show them if that is something
    /// new. This waits for the disk, and nothing else waits for it.
    pub fn refresh_issues(&self) {
        let _looking = self.0.looking_at_issues.lock();
        let _looking = _looking.expect("a look at the issues panicked");
        let (turn, began, dirs) = {
            let owner = self.owner();
            (owner.issues_turn, (owner.now)(), owner.shelves.dirs())
        };
        let files = &self.0.repo_files;
        let read = |(repo, dir): (RepoName, PathBuf)| {
            let shelf = issue::read(&*files.issues, &dir.join("issues"));
            let ledger = goals::read(&*files.goals, &dir);
            let plan = roadmap::read(&*files.roadmap, &dir);
            (repo, Look::of(shelf, ledger, plan))
        };
        let look: Vec<(RepoName, Look)> = dirs.into_iter().map(read).collect();
        let mut owner = self.owner();
        if owner.issues_turn == turn {
            owner.shelves.take_in(look, began);
            owner.keep_progress();
            owner.publish();
        }
    }

    /// The same as [`Self::give_up_refresh`], for the look at the issues and goals.
    pub fn give_up_refresh_issues(&self) {
        let mut owner = self.owner();
        owner.issues_turn.give_up();
        let now = (owner.now)();
        owner.shelves.give_up(OVERDUE, now);
        owner.publish();
    }

    /// Watch the free space on the disks of the listed repos, of their session homes and of
    /// `watched`, in `disks`, and measure what each repo takes there. Until this, nothing
    /// is watched. Only before the hub is cloned.
    pub fn with_disks(mut self, disks: impl disk::Disks + 'static, watched: Watched) -> Self {
        let shared = Arc::get_mut(&mut self.0);
        let shared = shared.expect("the hub is given its disks before it is shared");
        shared.disks = Box::new(disks);
        let owner = shared.owner.get_mut().expect("nothing panicked yet");
        owner.disks = disks::Disks::watching(&shared.runner, watched);
        self
    }

    /// Look at the free space on the disks, and show it if that is something new. The
    /// coordinator hears of each disk that became low; if that can't be recorded, the next
    /// look tries again. This waits for the disk, and nothing else waits for it.
    pub fn look_at_space(&self) {
        let _looking = self.0.measuring_space.lock();
        let _looking = _looking.expect("a look at the free space panicked");
        let (turn, places) = {
            let owner = self.owner();
            (owner.space_turn, owner.disks.places())
        };
        let looks = places.into_iter().map(|(place, path)| {
            let space = self.0.disks.space(&path);
            (place, space)
        });
        let looks = looks.collect();
        let falling = {
            let mut owner = self.owner();
            if owner.space_turn != turn {
                return;
            }
            owner.disks.take_space(looks);
            owner.publish();
            owner.disks.falling()
        };
        if falling.is_empty() {
            return;
        }
        let mut owner = self.writing();
        for device in owner.disks.falling() {
            let now = (owner.now)();
            let Some(text) = owner.disks.fell_text(device, now) else {
                continue;
            };
            let told = owner.tell_coordinator(text).map_err(|e| e.to_string());
            if let Some(problem) = owner.disks.told(device, told) {
                eprintln!("ludwig: {problem}");
            }
        }
        owner.publish();
    }

    /// The same as [`Self::give_up_refresh`], for the look at the free space.
    pub fn give_up_space(&self) {
        let mut owner = self.owner();
        owner.space_turn.give_up();
        owner.disks.give_up_space(OVERDUE);
        owner.publish();
    }

    /// Measure what each listed repo takes, one after another, and show each as it is
    /// measured. This waits for the disk, and nothing else waits for it.
    pub fn measure_sizes(&self) {
        let _measuring = self.0.measuring_sizes.lock();
        let _measuring = _measuring.expect("a measuring of the repos panicked");
        let stop = disk::Stop::default();
        let (turn, dirs) = {
            let owner = self.owner();
            // Under the owner's lock, so that a give-up before it stops this one.
            *self.0.sizes_stop.lock().expect("a give-up panicked") = stop.clone();
            (owner.sizes_turn, owner.disks.dirs())
        };
        for dirs in dirs {
            let began = (self.owner().now)();
            let checkout = self.0.disks.size(&dirs.checkout, &stop);
            let home = self.0.disks.size(&dirs.home, &stop);
            let mut owner = self.owner();
            if owner.sizes_turn != turn {
                return;
            }
            owner.disks.take_sizes(&dirs.repo, checkout, home, began);
            owner.publish();
        }
    }

    /// The same as [`Self::give_up_refresh`], for the measuring of the repos; the walk
    /// that goes on ends at its next directory.
    pub fn give_up_sizes(&self) {
        let mut owner = self.owner();
        self.0
            .sizes_stop
            .lock()
            .expect("a measuring panicked")
            .stop();
        owner.sizes_turn.give_up();
        owner.disks.give_up_sizes();
        owner.publish();
    }

    /// Look at what each listed repo has to push, in `refs`, and show it. Until this,
    /// nothing is looked at. Only before the hub is cloned.
    pub fn with_pushes(mut self, refs: impl ::pushes::Refs + 'static) -> Self {
        let shared = Arc::get_mut(&mut self.0);
        let shared = shared.expect("the hub is given its refs before it is shared");
        shared.refs = Box::new(refs);
        let owner = shared.owner.get_mut().expect("nothing panicked yet");
        owner.pushes = pushes::Pushes::new(&shared.runner);
        self
    }

    /// Look at what each listed repo has to push, and show it if that is something new.
    /// A repo whose remote has what it had to push at the look before hears so from Ludwig.
    /// This waits for git, and nothing else waits for it.
    pub fn refresh_pushes(&self) {
        let _looking = self.0.looking_at_pushes.lock();
        let _looking = _looking.expect("a look at the pushes panicked");
        let (turn, to_look) = {
            let owner = self.owner();
            (owner.pushes_turn, owner.pushes.to_look())
        };
        let looks = to_look.into_iter().map(|repo| {
            let look = ::pushes::look(&*self.0.refs, &repo.dir, repo.last.as_ref());
            (repo.repo, look)
        });
        let looks = looks.collect();
        let pushed = {
            let mut owner = self.owner();
            if owner.pushes_turn != turn {
                return;
            }
            let pushed = owner.pushes.take_in(looks);
            owner.publish();
            pushed
        };
        if pushed.is_empty() {
            return;
        }
        let mut owner = self.writing();
        for (repo, text) in pushed {
            let told = owner.tell(repo.clone(), text);
            if let Err(e) = told {
                eprintln!("ludwig: cannot tell {repo} what it pushed: {e}");
            }
        }
        owner.publish();
    }

    /// The same as [`Self::give_up_refresh`], for the look at the pushes.
    pub fn give_up_refresh_pushes(&self) {
        let mut owner = self.owner();
        owner.pushes_turn.give_up();
        owner
            .pushes
            .give_up(::pushes::RefsError(OVERDUE.to_owned()));
        owner.publish();
    }

    /// Hand an open issue to its repo: a message from the operator, and a start of its
    /// session unless one runs. Only one message waits for a reply per issue. If the start
    /// fails, the message waits for the next session, and the start's error comes back; if
    /// the session runs by then, that is what was wanted.
    pub fn work_on(&self, repo: &RepoName, issue: IssueNumber) -> Result<(), HubError> {
        let start = {
            let mut owner = self.writing();
            let unknown = || WorkError::UnknownIssue {
                repo: repo.clone(),
                issue,
            };
            let shelf = owner.shelves.of(repo);
            let shelf = shelf.ok_or_else(|| WorkError::NotListed(repo.clone()))?;
            let Some(Shelf::Read(issues)) = shelf else {
                return Err(unknown().into());
            };
            let found = issues.iter().find(|known| known.number == issue);
            let found = found.ok_or_else(unknown)?;
            if found.status != issue::Status::Open {
                let status = found.status.clone();
                let repo = repo.clone();
                return Err(WorkError::NotOpen {
                    repo,
                    issue,
                    status,
                }
                .into());
            }
            let text = work_on_text(&Graph::of(&owner.shelves), repo, found);
            let thread = owner.bus.threads(repo).issues.remove(&issue);
            if let Some((message, _)) = thread.and_then(|thread| thread.asked) {
                let repo = repo.clone();
                return Err(WorkError::Handed {
                    repo,
                    issue,
                    message,
                }
                .into());
            }
            let session = presence(&owner.sources(), repo);
            if session == Presence::Unknown {
                return Err(WorkError::CannotTell(repo.clone()).into());
            }
            let now = (owner.now)();
            let (_, facts) = owner.bus.write_to(repo.clone(), text, Some(issue), now)?;
            owner.record(facts)?;
            session == Presence::None
        };
        if start {
            // Started since the look, as by another click: the message waits for it.
            match self.start(repo, Conversation::New) {
                Err(HubError::Runner(RunnerError::RunsAlready(_))) => {}
                started => started?,
            }
        }
        Ok(())
    }

    /// Start the session of a listed repo.
    /// The operator's start ends a restart of Ludwig's that goes on.
    pub fn start(&self, repo: &RepoName, conversation: Conversation) -> Result<(), HubError> {
        self.overrule(repo)?;
        self.change(|runner| runner.start(repo, conversation))
    }

    /// Begin to end this run of a managed repo, and never a newer one. The operator's stop
    /// ends a restart of Ludwig's that goes on.
    pub fn stop(&self, repo: &RepoName, run: &RunId) -> Result<(), HubError> {
        self.overrule(repo)?;
        self.change(|runner| runner.stop(repo, run))
    }

    fn overrule(&self, repo: &RepoName) -> Result<(), HubError> {
        let mut owner = self.writing();
        let facts = owner.bus.operator_runs(repo, (owner.now)());
        Ok(owner.record(facts)?)
    }

    /// Check that the sessions that Ludwig started hear it, as of the last look: ping a
    /// repo that works with no hook for [`SILENT`], or leaves a message untaken for
    /// [`UNTAKEN`]; tell the coordinator of one that doesn't take the ping within
    /// [`ANSWER`], and restart that with its conversation, at most once in [`RESTARTS`].
    /// Each restart is done before this returns, and the coordinator hears how it went.
    /// A restart that a daemon before this one decided on, and didn't end, is ended here.
    /// A session that the operator has open in a terminal is never restarted.
    pub fn check_sessions(&self) -> Result<(), HubError> {
        let repos = self.0.runner.repos().iter();
        let joined = repos.map(|repo| {
            let joined = Joined::of(self.0.runner.joined(&repo.name));
            (repo.name.clone(), joined)
        });
        let joined: BTreeMap<_, _> = joined.collect();
        let restarts = self.writing().check(&joined)?;
        for (repo, run) in restarts {
            let outcome = self.restart(&repo, &run);
            let mut owner = self.writing();
            let now = (owner.now)();
            let failed = outcome.clone().err();
            let facts = owner.bus.ludwig_restarted(repo.clone(), failed, now);
            owner.record(facts)?;
            let text = checks::restart_told(&repo, &outcome);
            owner.tell_coordinator(text)?;
        }
        Ok(())
    }

    /// How a restart waits before it looks again, instead of sleeping: for tests.
    pub fn with_pause(mut self, pause: fn(std::time::Duration)) -> Self {
        let shared = Arc::get_mut(&mut self.0);
        shared
            .expect("the hub is given its pause before it is shared")
            .pause = pause;
        self
    }

    /// Stop this run, as `ludwig stop` does, and once it has ended start the repo's session
    /// again with its latest conversation, which it is only if that doesn't fail at once.
    /// One that was cut off goes on from where it was: a newer run is the one it started.
    fn restart(&self, repo: &RepoName, run: &RunId) -> Result<(), String> {
        self.stop_and_start(repo, run)?;
        self.goes_on(repo)
    }

    /// Whether the session that a restart started gets going: it fails, or ends, within
    /// [`AT_ONCE`], or it runs then. What it showed last stays on its deck: never in a fact,
    /// nor in a message.
    fn goes_on(&self, repo: &RepoName) -> Result<(), String> {
        let at_once = AT_ONCE.to_std().expect("a minute is no negative time");
        let mut waited = std::time::Duration::ZERO;
        loop {
            match self.run_of(repo) {
                Ok(Run::Failed { why, last, .. }) => {
                    let deck = match last.0.is_empty() {
                        true => "",
                        false => "; its last lines are on its deck",
                    };
                    return Err(format!(
                        "it was started again, and failed at once: {why}{deck}"
                    ));
                }
                Ok(Run::Stopped) => return Err("it was started again, and ended at once".into()),
                _ if waited < at_once => {}
                Ok(Run::Running { .. }) => return Ok(()),
                Ok(Run::LeftBehind { processes }) => {
                    let left = runner::count(&processes);
                    return Err(format!(
                        "it was started again, and ended at once, leaving {left} behind"
                    ));
                }
                Err(e) => {
                    return Err(format!(
                        "it was started again, but what became of it can't be told: {e}"
                    ));
                }
            }
            (self.0.pause)(RESTART_POLL);
            waited += RESTART_POLL;
        }
    }

    fn stop_and_start(&self, repo: &RepoName, run: &RunId) -> Result<(), String> {
        let said = |e: HubError| e.to_string();
        match self.run_of(repo).map_err(said)? {
            Run::Running { id, .. } if id == *run => {
                self.change(|runner| runner.stop(repo, run)).map_err(said)?;
            }
            Run::Running { .. } => return Ok(()),
            Run::LeftBehind { .. } | Run::Stopped | Run::Failed { .. } => {}
        }
        let mut waited = std::time::Duration::ZERO;
        // Processes that are left behind may still be on their way out.
        let error = loop {
            let left = match self.run_of(repo).map_err(said)? {
                Run::Running { id, .. } if id == *run => RestartError::StillRuns(RESTART_WAIT),
                Run::LeftBehind { processes } => {
                    RestartError::LeftBehind(runner::count(&processes), RESTART_WAIT)
                }
                Run::Running { .. } | Run::Stopped | Run::Failed { .. } => {
                    let start = |runner: &Runner| runner.start(repo, Conversation::Latest);
                    return self.change(start).map_err(said);
                }
            };
            if waited >= RESTART_WAIT {
                break left;
            }
            (self.0.pause)(RESTART_POLL);
            waited += RESTART_POLL;
        };
        Err(error.to_string())
    }

    /// What there is for a managed repo now.
    pub fn run_of(&self, repo: &RepoName) -> Result<Run, HubError> {
        Ok(self.0.runner.look(repo)?)
    }

    fn change(
        &self,
        change: impl FnOnce(&Runner) -> Result<(), RunnerError>,
    ) -> Result<(), HubError> {
        let outcome = change(&self.0.runner);
        self.refresh();
        Ok(outcome?)
    }

    /// Who speaks, if the door lets the claim in.
    pub fn admit(&self, door: &Door, claim: Sender) -> Result<Speaker, HubError> {
        Ok(door.admit(claim, &self.owner().bus)?)
    }

    /// The repos that need a door of their own: those on the operator's list, and others for
    /// as long as their session runs.
    pub fn need_doors(&self) -> Vec<RepoName> {
        let owner = self.owner();
        owner.runs.known.iter().map(|k| k.name.clone()).collect()
    }

    /// What is wrong with the page's door on the network now, such as its certificate; it
    /// replaces what was wrong before.
    pub fn network_has(&self, problem: Option<String>) {
        let mut owner = self.owner();
        owner.network = problem;
        owner.publish();
    }

    /// What is wrong with the doors now; it replaces what was wrong before.
    pub fn doors_have(&self, problems: Vec<String>) {
        let mut owner = self.owner();
        owner.runs.doors = problems;
        owner.publish();
    }

    /// `issue` is one of the speaker's repo, here and below. A send with a `key` that the
    /// speaker sent before, here and below, records nothing again: it comes to what was
    /// recorded then.
    pub fn say(
        &self,
        speaker: &Speaker,
        to: Option<RepoName>,
        text: String,
        issue: Option<IssueNumber>,
        key: Option<SendKey>,
    ) -> Result<MessageId, HubError> {
        let status = to.is_none();
        let id = self.send_once(speaker, key, Vec::new(), |bus, _, now| {
            bus.say(speaker, to, text, issue, now)
        })?;
        if status {
            self.done_doing(speaker);
        }
        Ok(id)
    }

    /// What the session does now, until it says a status or is blocked, or it ends. Never
    /// stored.
    pub fn doing(&self, speaker: &Speaker, text: String) -> Result<(), HubError> {
        let text = check_doing(&text)?;
        let mut owner = self.owner();
        let now = (owner.now)();
        owner.progress.set(speaker, text, now)?;
        owner.publish();
        Ok(())
    }

    /// The speaker, or its subagent `agent`, works on this issue of its repo now, instead
    /// of the one it named before; until the issue is done in the repo's issues, or the
    /// session ends. Idle is no end. Only an issue that the repo's issues have, not done.
    /// With a text, the session says what it does too, as with [`Self::doing`]: both are
    /// taken, or neither. Never stored.
    pub fn on_issue(
        &self,
        speaker: &Speaker,
        agent: Option<String>,
        issue: IssueNumber,
        text: Option<String>,
    ) -> Result<(), HubError> {
        if let Some(agent) = &agent {
            progress::check_agent_id(agent)?;
        }
        let text = text.as_deref().map(check_doing).transpose()?;
        let mut owner = self.owner();
        let repo = speaker.repo();
        let shelf = owner.shelves.of(repo);
        let shelf = shelf.ok_or_else(|| OnIssueError::NotListed(repo.clone()))?;
        let unknown = || OnIssueError::Unknown {
            repo: repo.clone(),
            issue,
        };
        let Some(Shelf::Read(issues)) = shelf else {
            return Err(unknown().into());
        };
        let found = issues.iter().find(|known| known.number == issue);
        let status = &found.ok_or_else(unknown)?.status;
        if status.is_closed() {
            let repo = repo.clone();
            let status = status.clone();
            return Err(OnIssueError::Closed {
                repo,
                issue,
                status,
            }
            .into());
        }
        if text.is_some() && !owner.progress.may_say(speaker) {
            return Err(DoingError::Proven.into());
        }
        let now = (owner.now)();
        owner.progress.name(speaker, agent, issue, now)?;
        if let Some(text) = text {
            owner.progress.set(speaker, text, now)?;
        }
        owner.keep_progress();
        owner.publish();
        Ok(())
    }

    /// What Claude Code's hooks tell of a session in a sandbox, in the `sequence` of its
    /// reports, and what it counted as missed. Only through its repo's own door. Never
    /// stored.
    pub fn told(
        &self,
        speaker: &Speaker,
        reported: Reported,
        sequence: u64,
        missed: Option<Missed>,
    ) -> Result<(), HubError> {
        if !speaker.is_proven() {
            return Err(DoingError::NotOwnDoor.into());
        }
        if let Reported::Doing(Doing::Waiting { what: Some(what) }) = &reported
            && check_doing(what)? != *what
        {
            return Err(DoingError::Unprintable(what.clone()).into());
        }
        if let Reported::Agent { id, .. } = &reported {
            progress::check_agent_id(id)?;
        }
        let mut owner = self.owner();
        let now = (owner.now)();
        let (repo, session) = (speaker.repo(), speaker.session());
        let report = sessions::Report {
            reported,
            sequence,
            missed,
        };
        owner.activities.tell(repo, session, report, now)?;
        owner.keep_progress();
        owner.publish();
        Ok(())
    }

    /// Whether a session of the speaker's repo waits for its next message now. Only for a
    /// session whose hooks report during the run that Ludwig started, through its repo's
    /// own door: for any other it can't be told whom the answer is about.
    pub fn listening(&self, speaker: &Speaker) -> Result<bool, HubError> {
        if !speaker.is_proven() {
            return Err(DoingError::NotOwnDoor.into());
        }
        let owner = self.owner();
        let (repo, session) = (speaker.repo(), speaker.session());
        if !owner.activities.reports(repo, session, &owner.runs) {
            return Err(DoingError::UnknownSession.into());
        }
        Ok(owner.calls.listening(repo, (owner.now)()))
    }

    fn done_doing(&self, speaker: &Speaker) {
        let mut owner = self.owner();
        owner.progress.clear(speaker);
        owner.publish();
    }

    pub fn ask(
        &self,
        speaker: &Speaker,
        ask: Ask,
        files: Vec<File>,
        key: Option<SendKey>,
    ) -> Result<MessageId, HubError> {
        self.send_once(speaker, key, files, |bus, files, now| {
            bus.ask(speaker, ask, files, now)
        })
    }

    pub fn show(
        &self,
        speaker: &Speaker,
        text: String,
        files: Vec<File>,
        issue: Option<IssueNumber>,
        key: Option<SendKey>,
    ) -> Result<MessageId, HubError> {
        self.send_once(speaker, key, files, |bus, files, now| {
            bus.show(speaker, text, files, issue, now)
        })
    }

    /// A message of the speaker's, once for its key.
    fn send_once(
        &self,
        speaker: &Speaker,
        key: Option<SendKey>,
        files: Vec<File>,
        decide: impl FnOnce(
            &Bus,
            Vec<Attachment>,
            DateTime<Utc>,
        ) -> Result<(MessageId, Vec<Fact>), Refusal>,
    ) -> Result<MessageId, HubError> {
        self.send(files, |bus, files, now| {
            bus.once(speaker, key.as_ref(), || decide(bus, files, now))
        })
    }

    /// The files are stored before the fact that refers to them. If that fact can't be
    /// stored, they stay behind, unused and harmless. A send that was recorded before
    /// stores nothing.
    fn send(
        &self,
        files: Vec<File>,
        decide: impl FnOnce(&Bus, Vec<Attachment>, DateTime<Utc>) -> Result<Once<MessageId>, Refusal>,
    ) -> Result<MessageId, HubError> {
        let attachments = attachment::attach(&files)?;
        let mut owner = self.writing();
        let (id, facts) = match decide(&owner.bus, attachments.clone(), (owner.now)())? {
            Once::New(id, facts) => (id, facts),
            Once::Before(recorded) => return Ok(recorded.message()?),
        };
        let store = owner.files.clone();
        owner.unlocked(|_| {
            let mut put = attachments.iter().zip(&files);
            put.try_for_each(|(attachment, file)| store.put(&attachment.hash, &file.contents))
        })?;
        owner.record(facts)?;
        Ok(id)
    }

    /// A message from the operator to a repo.
    pub fn write_to(&self, repo: RepoName, text: String) -> Result<MessageId, HubError> {
        self.send(Vec::new(), |bus, _, now| {
            let (id, facts) = bus.write_to(repo, text, None, now)?;
            Ok(Once::New(id, facts))
        })
    }

    /// The speaker's repo can't go on, why, and what it waits on; the coordinator hears of
    /// it at once, unless it waits for the operator's answer to an open question.
    pub fn blocked(
        &self,
        speaker: &Speaker,
        reason: String,
        issue: Option<IssueNumber>,
        on: WaitsOn,
        key: Option<SendKey>,
    ) -> Result<(), HubError> {
        let coordinator: RepoName = COORDINATOR.parse().expect("a good name");
        self.settle_once(speaker, key, |bus, now| {
            bus.blocked(
                speaker,
                reason.clone(),
                issue,
                on.clone(),
                &coordinator,
                now,
            )
        })?;
        self.done_doing(speaker);
        Ok(())
    }

    /// The speaker's repo goes on; with an issue, only a block about that issue ends.
    /// Whether it was blocked, so that the block ended: a block whose run ended is none.
    /// A try after one that ended the block says that it ended.
    pub fn unblocked(
        &self,
        speaker: &Speaker,
        issue: Option<IssueNumber>,
        key: Option<SendKey>,
    ) -> Result<bool, HubError> {
        let decide = |owner: &Owner| {
            owner.bus.once(speaker, key.as_ref(), || {
                // A block whose run ended is none.
                if owner.sources().block_of(speaker.repo()).is_none() {
                    return Ok((false, Vec::new()));
                }
                let facts = owner.bus.unblocked(speaker, issue, (owner.now)())?;
                Ok((!facts.is_empty(), facts))
            })
        };
        // What changes nothing waits for no store.
        match decide(&self.owner())? {
            Once::New(true, _) => {}
            Once::New(false, _) => return Ok(false),
            Once::Before(recorded) => return Ok(recorded.done().map(|()| true)?),
        }
        let mut owner = self.writing();
        match decide(&owner)? {
            Once::New(ended, facts) => {
                owner.record(facts)?;
                Ok(ended)
            }
            Once::Before(recorded) => Ok(recorded.done().map(|()| true)?),
        }
    }

    /// A session is there, though it has nothing to say yet.
    pub fn arrive(&self, speaker: &Speaker) -> Result<(), HubError> {
        self.settle(|bus, now| Ok(bus.arrive(speaker, now)))
    }

    /// Hand out the oldest message to the speaker's repo that no session has taken. No other session
    /// gets it for as long as this one has to [take](Self::take) it; this one gets it again
    /// if it asks again meanwhile, as when the reply was lost. For a while, the repo is
    /// shown as listening.
    pub fn next_message(&self, speaker: &Speaker) -> Option<Incoming> {
        let mut owner = self.owner();
        let now = (owner.now)();
        owner.calls.next_message(speaker.repo(), now);
        owner.progress.polls(speaker, now);
        owner.publish();
        // A message from the future was handed out before the clock was set back.
        owner
            .handed_out
            .retain(|_, (_, at)| *at <= now && now < *at + HANDOVER);
        let session = speaker.session();
        let free = |id: &MessageId| owner.handed_out.get(id).is_none_or(|(to, _)| to == session);
        let next = owner
            .bus
            .untaken(speaker)
            .find(|message| free(&message.id))?;
        let handed = (session.clone(), now);
        owner.handed_out.entry(next.id).or_insert(handed);
        Some(next)
    }

    /// A session has got a message to its repo, so that nobody else needs to.
    pub fn take(&self, speaker: &Speaker, message: MessageId) -> Result<(), HubError> {
        self.settle(|bus, now| bus.take(speaker, message, now))
    }

    /// What a repo took but still has to answer, oldest first.
    pub fn unanswered(&self, speaker: &Speaker) -> Vec<Incoming> {
        self.owner().bus.unanswered(speaker).collect()
    }

    /// A session's reply to a message to its repo.
    pub fn reply_from(
        &self,
        speaker: &Speaker,
        item: MessageId,
        text: String,
        key: Option<SendKey>,
    ) -> Result<(), HubError> {
        self.settle_once(speaker, key, |bus, now| {
            bus.reply_from(speaker, item, text.clone(), now)
        })
    }

    /// The repos that were ever heard from, most recent first.
    pub fn repos(&self) -> Vec<RepoName> {
        self.owner().bus.repos().cloned().collect()
    }

    /// The operator's reply, which closes the item.
    pub fn reply(&self, item: MessageId, text: String) -> Result<(), HubError> {
        self.settle(|bus, now| bus.reply(item, text.clone(), now))
    }

    /// The operator's answers to some parts of a question to him, which closes once every
    /// part is answered.
    pub fn answer(&self, item: MessageId, filled: Filled) -> Result<(), HubError> {
        self.settle(|bus, now| bus.answer(item, filled.clone(), now))
    }

    /// The operator amends his answer to a part of a question to him; the repo that asked
    /// is told in a message from him, which wants a reply.
    pub fn amend(&self, item: MessageId, part: PartNo, text: String) -> Result<(), HubError> {
        self.settle(|bus, now| bus.amend(item, part, text.clone(), now))
    }

    /// What the operator wrote in the boxes of a question but didn't submit: these parts
    /// replace those kept for it, and a blank one is none. Only parts not answered yet of
    /// an open question to him have drafts.
    pub fn save_drafts(
        &self,
        item: MessageId,
        parts: Vec<(PartNo, String)>,
    ) -> Result<(), HubError> {
        // Saves go one at a time, so the last one written is the last one decided.
        let keeper = self.0.keeper.lock().expect("a save of drafts panicked");
        if let Some(stuck) = &keeper.stuck {
            return Err(DraftsError::Stuck(stuck.clone()).into());
        }
        let (drafts, bytes) = {
            let owner = self.owner();
            let drafts = owner.drafts.with(&owner.bus, item, parts)?;
            let bytes = drafts.to_bytes(&owner.drafts)?;
            (drafts, bytes)
        };
        keeper.store.write(&bytes).map_err(DraftsError::Write)?;
        let mut owner = self.owner();
        owner.drafts = drafts;
        owner.publish();
        Ok(())
    }

    /// The operator read a document, which closes it.
    pub fn read(&self, document: MessageId) -> Result<(), HubError> {
        self.settle(|bus, now| bus.read(document, now))
    }

    /// The operator puts an open item off, or takes it back.
    pub fn later(&self, item: MessageId, later: bool) -> Result<(), HubError> {
        self.settle(|bus, now| bus.later(item, later, now))
    }

    /// Decided under the owner's lock alone: what changes nothing, or is refused, waits for
    /// no other store. What changes something is decided again by the writer, as another
    /// may have stored something in between.
    fn settle(
        &self,
        decide: impl Fn(&Bus, DateTime<Utc>) -> Result<Vec<Fact>, Refusal>,
    ) -> Result<(), HubError> {
        {
            let owner = self.owner();
            if decide(&owner.bus, (owner.now)())?.is_empty() {
                return Ok(());
            }
        }
        let mut owner = self.writing();
        let facts = decide(&owner.bus, (owner.now)())?;
        Ok(owner.record(facts)?)
    }

    /// What a send of the speaker's that is no message decides, once for its key.
    fn settle_once(
        &self,
        speaker: &Speaker,
        key: Option<SendKey>,
        decide: impl Fn(&Bus, DateTime<Utc>) -> Result<Vec<Fact>, Refusal>,
    ) -> Result<(), HubError> {
        self.settle(|bus, now| {
            let once = bus.once(speaker, key.as_ref(), || Ok(((), decide(bus, now)?)))?;
            match once {
                Once::New((), facts) => Ok(facts),
                Once::Before(recorded) => recorded.done().map(|()| Vec::new()),
            }
        })
    }

    /// Where an item stands. For a while, the repo is shown as asking it.
    pub fn answer_to(&self, speaker: &Speaker, item: MessageId) -> Result<Answer, Refusal> {
        let mut owner = self.owner();
        let answer = owner.bus.answer_to(speaker, item)?;
        let now = (owner.now)();
        owner.calls.answer_to(speaker.repo(), item, now);
        owner.progress.polls(speaker, now);
        owner.publish();
        Ok(answer)
    }

    /// All files of a message, as they were when it was sent, for a repo that it is from or
    /// to.
    pub fn files(&self, speaker: &Speaker, item: MessageId) -> Result<Vec<File>, HubError> {
        let (attachments, files) = {
            let owner = self.owner();
            let attachments = owner.bus.files(speaker, item)?.to_vec();
            (attachments, owner.files.clone())
        };
        let read = |file: Attachment| {
            let contents = files.get(&file.hash)?;
            let name = file.name;
            Ok(File { name, contents })
        };
        attachments.into_iter().map(read).collect()
    }

    /// The contents of an item's file, for the operator.
    pub fn file(&self, item: MessageId, n: usize) -> Result<(FileKind, Vec<u8>), HubError> {
        let (file, files) = {
            let owner = self.owner();
            (owner.bus.file(item, n)?.clone(), owner.files.clone())
        };
        Ok((file.kind, files.get(&file.hash)?))
    }

    /// A new code that pairs one device, for a while; the one before it is dead. Only for
    /// the page on this computer: it is never in the view.
    pub fn pairing_code(&self) -> Code {
        let mut owner = self.owner();
        let now = (owner.now)();
        owner.pairing.issue(now)
    }

    /// Spend the pairing code and pair a device: the key it proves itself with from now on.
    pub fn pair(&self, code: &str, name: DeviceName) -> Result<Token, HubError> {
        let mut owner = self.writing();
        let now = (owner.now)();
        owner.pairing.redeem(code, now)?;
        let token = Token::new(&mut *owner.random);
        let paired = owner.devices.pair(name, &token, now);
        let fact = owner.bus.of_device(paired, now);
        owner.record(vec![fact])?;
        Ok(token)
    }

    /// The paired device that `token` proves, if any.
    pub fn admit_device(&self, token: &Token) -> Option<DeviceId> {
        self.owner().devices.admit(token)
    }

    pub fn is_paired(&self, device: DeviceId) -> bool {
        self.owner().devices.is_paired(device)
    }

    /// The device may no longer use the page. Its event streams end at the next view, which
    /// this change is.
    pub fn revoke(&self, device: DeviceId) -> Result<(), HubError> {
        let mut owner = self.writing();
        let now = (owner.now)();
        let revoked = owner.devices.revoke(device)?;
        let fact = owner.bus.of_device(revoked, now);
        Ok(owner.record(vec![fact])?)
    }

    /// The current view and every later one. `None` once the hub is closed. What an old look
    /// at the sessions or the issues found isn't shown as current.
    pub fn subscribe(&self) -> Option<watch::Receiver<Arc<View>>> {
        let mut owner = self.owner();
        owner.publish();
        let views = owner.views.as_ref().map(watch::Sender::subscribe);
        self.0.visits.notify_waiters();
        views
    }

    /// Until somebody is subscribed. Every look that waits goes on.
    pub async fn watched(&self) {
        loop {
            // Listening before the check, so that a visit in between isn't missed.
            let mut visit = std::pin::pin!(self.0.visits.notified());
            visit.as_mut().enable();
            if self.is_watched() {
                return;
            }
            visit.await;
        }
    }

    fn is_watched(&self) -> bool {
        let owner = self.owner();
        owner
            .views
            .as_ref()
            .is_some_and(|views| views.receiver_count() > 0)
    }

    /// End every subscription, so that nothing waits for a next view.
    pub fn close(&self) {
        self.owner().views = None;
    }

    #[track_caller]
    fn owner(&self) -> Held<'_, Owner> {
        Held::lock(&self.0.owner, OWNER)
    }

    /// For what records facts.
    #[track_caller]
    fn writing(&self) -> Writing<'_> {
        Writing::begin(&self.0)
    }
}

/// Whether the operator has the repo's session open, as it was looked at; one that wasn't
/// looked at can't be told.
fn joined_of(joined: &BTreeMap<RepoName, Joined>, repo: &RepoName) -> Joined {
    let unseen = || Joined::CannotTell("it wasn't looked at".into());
    joined.get(repo).cloned().unwrap_or_else(unseen)
}

/// "work on #N (title)", and what it waits for that isn't done, if anything. The message
/// is recorded as from the operator, so it carries no other repo's text: a need is named
/// by its repo, number and state only.
fn work_on_text(graph: &Graph, repo: &RepoName, issue: &issue::Issue) -> String {
    let work = format!("work on {} ({})", issue.number, issue.title);
    let waits: Vec<_> = graph
        .needs(repo, issue.number)
        .iter()
        .filter(|need| need.state != NeedState::Done)
        .map(
            |Need {
                 repo,
                 number,
                 state,
                 ..
             }| format!("{repo}{number} ({state})"),
        )
        .collect();
    if waits.is_empty() {
        return work;
    }
    format!("{work}; it waits for {}", waits.join(", "))
}

impl Owner {
    /// Fold in facts that are stored.
    fn apply(&mut self, facts: Vec<Fact>) {
        for fact in facts.iter().filter_map(bus::device_fact) {
            self.devices.apply(fact);
        }
        facts.iter().for_each(|fact| self.errands.apply(fact));
        self.bus.apply(facts);
        self.publish();
    }
}

impl Writing<'_> {
    /// One step of the checks for each listed repo whose run Ludwig started and that runs,
    /// as the last look found it: the runs to restart.
    fn check(
        &mut self,
        joined: &BTreeMap<RepoName, Joined>,
    ) -> Result<Vec<(RepoName, RunId)>, HubError> {
        self.fold_now();
        let now = (self.now)();
        let running: Vec<_> = self
            .runs
            .known
            .iter()
            .filter(|known| known.listed.is_some() && !known.stale)
            .filter_map(|known| match &known.run {
                Some(Run::Running { id, since, .. }) => {
                    Some((known.name.clone(), id.clone(), *since))
                }
                _ => None,
            })
            .collect();
        let owner = &mut **self;
        let running_now = |repo: &RepoName| running.iter().any(|(name, ..)| name == repo);
        let bus = &owner.bus;
        owner
            .checks
            .keep(running_now, |repo| bus.last_restart(repo));
        let mut restarts = self.cut_off(joined, now)?;
        for (repo, run, since) in running {
            if restarts.iter().any(|(restarting, _)| *restarting == repo) {
                continue;
            }
            let owner = &mut **self;
            let seen = Seen {
                run: run.clone(),
                since,
                working: owner.nows.working(&repo),
                heard: owner.activities.last_heard(&repo, &owner.runs),
                untaken: owner.bus.untaken_since(&repo),
                restart: owner.bus.last_restart(&repo),
                joined: joined_of(joined, &repo),
            };
            let bus = &owner.bus;
            let step = owner.checks.step(&repo, &seen, |m| bus.is_taken(m), now);
            match step {
                None => {}
                Some(Step::Ping) => {
                    let (id, mut facts) =
                        self.bus.ludwig_writes_to(repo.clone(), checks::ping, now)?;
                    let sent = CheckStep::Sent;
                    facts.push(self.bus.ludwig_checks(repo.clone(), id, sent, now));
                    self.record(facts)?;
                    self.checks.pinged(&repo, run, id, now);
                }
                Some(Step::NotResponding { ping, decided }) => {
                    let text = checks::not_responding(&repo, ping, &decided);
                    if let Decided::Restart(run) = &decided {
                        let facts = self.bus.ludwig_restarts(repo.clone(), run.0.clone(), now);
                        self.record(facts)?;
                    }
                    self.tell_coordinator(text)?;
                    if let Decided::Restart(run) = decided {
                        restarts.push((repo.clone(), run));
                    }
                }
            }
        }
        self.tell_still_blocked(now)?;
        self.read_replies(now)?;
        self.publish();
        Ok(restarts)
    }

    /// The restarts that a daemon before this one began and didn't end, which this one
    /// ends: while the run it stopped is the one that ran, nothing else ended it, it was
    /// decided on less than [`CUT_OFF`] ago, and the operator doesn't have the session open.
    /// Any other is dropped, and the coordinator told.
    fn cut_off(
        &mut self,
        joined: &BTreeMap<RepoName, Joined>,
        now: DateTime<Utc>,
    ) -> Result<Vec<(RepoName, RunId)>, HubError> {
        let looked = self.runs.known.iter();
        let looked = looked.filter(|known| known.listed.is_some() && !known.stale);
        let looked = looked.filter_map(|known| Some((known.name.clone(), known.run.clone()?)));
        let looked: Vec<_> = looked.collect();
        let mut restarts = Vec::new();
        for (repo, run) in looked {
            let Some(restart) = self.bus.last_restart(&repo).filter(|r| r.goes_on()) else {
                continue;
            };
            let stopped = RunId(restart.run.clone());
            let dropped = match run {
                _ if now - restart.at > CUT_OFF => Some(format!(
                    "a daemon was cut off in it more than {} minutes ago, so Ludwig left it",
                    CUT_OFF.num_minutes()
                )),
                Run::Running { id, .. } if id != stopped => {
                    Some("another run of it started meanwhile, so Ludwig left it".to_owned())
                }
                _ if joined.get(&repo) != Some(&Joined::No) => continue,
                Run::Running { .. }
                | Run::Stopped
                | Run::Failed { .. }
                | Run::LeftBehind { .. } => None,
            };
            match dropped {
                None => restarts.push((repo, stopped)),
                Some(why) => {
                    let facts = self
                        .bus
                        .ludwig_restarted(repo.clone(), Some(why.clone()), now);
                    self.record(facts)?;
                    self.tell_coordinator(checks::restart_told(&repo, &Err(why)))?;
                }
            }
        }
        Ok(restarts)
    }

    /// Tell the coordinator what it hasn't heard yet of each standing block on the
    /// operator, as [`checks::block_news`] decides, each once per block. The message and
    /// the fact that it was told are stored together, so that a failed send is tried again
    /// at the next check, and a daemon that starts again doesn't tell it again.
    fn tell_still_blocked(&mut self, now: DateTime<Utc>) -> Result<(), HubError> {
        let coordinator: RepoName = COORDINATOR.parse().expect("a good name");
        let sources = self.sources();
        let on_operator = sources.bus.blocks().filter(|(repo, block)| {
            let standing = sources.block_of(repo).is_some() && **repo != coordinator;
            standing && block.on == WaitsOn::Operator
        });
        let news = on_operator.filter_map(|(repo, block)| {
            let awaiting = sources.bus.awaiting(repo, block.at);
            let news = checks::block_news(block, &awaiting, now)?;
            Some((repo.clone(), checks::block_told(repo, block, news), news))
        });
        let news: Vec<_> = news.collect();
        for (repo, text, news) in news {
            let (_, mut facts) = self
                .bus
                .ludwig_writes_to(coordinator.clone(), |_| text, now)?;
            facts.push(self.bus.ludwig_told_block(repo, news, now));
            self.record(facts)?;
        }
        Ok(())
    }

    /// Hold each reply to a check against the repo's deck, as [`checks::reply_step`] decides:
    /// settle one that fits, ask the repo again once when it doesn't, or took the check and
    /// didn't reply, and tell the coordinator once if it still doesn't, or its session ended
    /// first. Every check ends so, and what comes after is not read. Each step is stored with its message, so a
    /// failed one is tried again at the next check and none is made twice.
    fn read_replies(&mut self, now: DateTime<Utc>) -> Result<(), HubError> {
        let coordinator: RepoName = COORDINATOR.parse().expect("a good name");
        let sources = self.sources();
        let steps = sources.bus.open_pings().filter_map(|ping| {
            let stands = sources.stands_of(ping.repo);
            let run = checks::Run::of(sources.runs.read_run_of(ping.repo), ping.at)?;
            let step = checks::reply_step(&ping, &stands, run, now)?;
            Some((ping.repo.clone(), ping.id, step))
        });
        let steps: Vec<_> = steps.collect();
        for (repo, ping, step) in steps {
            let facts = match step {
                ReplyStep::Settle => {
                    vec![self.bus.ludwig_checks(repo, ping, CheckStep::Settled, now)]
                }
                ReplyStep::FollowUp(misfit) => {
                    let text = |id| checks::follow_up(ping, &misfit, id);
                    let (message, mut facts) =
                        self.bus.ludwig_writes_to(repo.clone(), text, now)?;
                    let step = CheckStep::FollowedUp { message };
                    facts.push(self.bus.ludwig_checks(repo, ping, step, now));
                    facts
                }
                ReplyStep::Tell(told) => {
                    let text = checks::misfit_told(&repo, ping, &told);
                    let to = coordinator.clone();
                    let (_, mut facts) = self.bus.ludwig_writes_to(to, |_| text, now)?;
                    facts.push(self.bus.ludwig_checks(repo, ping, CheckStep::Told, now));
                    facts
                }
            };
            self.record(facts)?;
        }
        Ok(())
    }

    /// A message from Ludwig itself to the coordinator's repo.
    fn tell_coordinator(&mut self, text: String) -> Result<(), HubError> {
        let coordinator: RepoName = COORDINATOR.parse().expect("a good name");
        let now = (self.now)();
        let (_, facts) = self.bus.ludwig_writes_to(coordinator, |_| text, now)?;
        Ok(self.record(facts)?)
    }

    /// A message from Ludwig itself to a repo that only tells, and wants no reply.
    fn tell(&mut self, repo: RepoName, text: impl std::fmt::Display) -> Result<(), HubError> {
        let now = (self.now)();
        let (_, facts) = self.bus.ludwig_tells(repo, |_| text.to_string(), now)?;
        Ok(self.record(facts)?)
    }
}

impl Owner {
    /// What a session that ended said it does is gone for good, and so are the reports of
    /// a run that ended.
    fn keep_progress(&mut self) {
        self.activities.keep_reports(&self.runs);
        let sources = self.sources();
        let gone = self.progress.not(|key, said| sources.goes_on(key, said));
        let ended: Vec<_> = self
            .progress
            .naming_all()
            .filter(|(who, named)| !sources.still_on(who, named))
            .map(|(who, _)| who.clone())
            .collect();
        self.progress.forget(&gone);
        self.progress.forget_named(&ended);
    }

    fn sources(&self) -> Sources<'_> {
        Sources {
            bus: &self.bus,
            runs: &self.runs,
            activities: &self.activities,
            shelves: &self.shelves,
            disks: &self.disks,
            pushes: &self.pushes,
            calls: &self.calls,
            checks: &self.checks,
            progress: &self.progress,
            nows: &self.nows,
            devices: &self.devices,
            errands: &self.errands,
            drafts: &self.drafts,
            network: self.network.as_deref(),
            now: (self.now)(),
        }
    }

    /// Send the view, unless it looks like the last one.
    /// Forget what is too old to show: looks that no longer tell what is now, and what
    /// runs printed that nobody fetched in time.
    fn age(&mut self, now: DateTime<Utc>) {
        self.activities.age(now);
        self.shelves.age(now);
        self.errands.age(now);
    }

    /// What each repo with a deck does now, folded into what it did before.
    fn fold_now(&mut self) {
        let now = (self.now)();
        self.activities.forget_lost_agents(&self.runs, now);
        let mut nows = std::mem::take(&mut self.nows);
        let sources = self.sources();
        nows.fold(&sources, decks::repos(&sources));
        self.nows = nows;
    }

    /// Show the view, of what is not too old to show.
    fn publish(&mut self) {
        self.age((self.now)());
        self.fold_now();
        let Some(views) = &self.views else { return };
        let view = (self.show)(&self.sources());
        views.send_if_modified(|last| {
            let changed = **last != view;
            if changed {
                *last = Arc::new(view);
            }
            changed
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::sessions::{Doing, Listed, MemorySessions, Sessions};
    use attachment::ContentHash;
    use fact_log::MemoryLog;
    use file_store::{MemoryStorage, Storage};
    use issue::MemoryFiles;
    use progress::UNHEARD;
    use repos::{Bytes, Repo};
    use runner::{Memory, MemoryUnits, Units, Usage, Why};
    use std::io;
    use std::sync::mpsc::{self, Receiver, channel};

    fn now() -> DateTime<Utc> {
        "2026-12-21T11:03:00Z".parse().unwrap()
    }

    fn no_repos() -> Runner {
        Runner::new(Vec::new(), MemoryUnits::new(now))
    }

    fn no_sessions() -> Watch {
        watching(MemorySessions::default())
    }

    fn no_issues() -> MemoryFiles {
        MemoryFiles::default()
    }

    /// Every directory is a repo.
    fn watching(sessions: impl Sessions + 'static) -> Watch {
        Watch::new(sessions, |dir| {
            let name = dir.file_name().and_then(|name| name.to_str());
            Ok(name.map(|name| name.parse().unwrap()))
        })
    }

    fn open(log: impl Log + 'static) -> Hub {
        open_with(log, MemoryStorage::default())
    }

    fn open_with(log: impl Log + 'static, files: impl Storage + 'static) -> Hub {
        Hub::open(
            log,
            FileStore::new(files),
            now,
            Utc,
            no_repos(),
            no_sessions(),
            crate::Files::memory(no_issues()),
            crate::Stores::in_memory(),
            vec![],
        )
        .unwrap()
    }

    fn file(contents: &str) -> File {
        File {
            name: "VISION.md".into(),
            contents: contents.into(),
        }
    }

    fn sender() -> Speaker {
        session("session-a")
    }

    /// A session of ludwig, by its own word.
    fn session(id: &str) -> Speaker {
        Door::Shared.admit(claim(id), &Bus::default()).unwrap()
    }

    fn claim(id: &str) -> Sender {
        Sender {
            id: id.parse().unwrap(),
            dir: "/projects/ludwig".into(),
            repo: "ludwig".parse().unwrap(),
        }
    }

    /// Reads like an empty log, but is full.
    struct FullLog;

    impl Log for FullLog {
        fn read(&self) -> Result<Vec<Fact>, LogError> {
            Ok(Vec::new())
        }

        fn append(&mut self, _: &[Fact]) -> Result<(), LogError> {
            Err(LogError::Broken)
        }
    }

    /// Has no room for a file.
    struct FullStorage;

    impl Storage for FullStorage {
        fn write(&self, _: &ContentHash, _: &[u8]) -> io::Result<()> {
            Err(io::ErrorKind::StorageFull.into())
        }

        fn read(&self, _: &ContentHash) -> io::Result<Vec<u8>> {
            Err(io::ErrorKind::NotFound.into())
        }
    }

    #[test]
    fn everything_survives_a_restart() {
        let (log, files) = (MemoryLog::default(), MemoryStorage::default());
        let hub = open_with(log.clone(), files.clone());
        let ask = |text: &str| {
            hub.ask(&sender(), Ask::new(None, text), vec![], None)
                .unwrap()
        };
        let (answered, put_off) = (ask("Which port?"), ask("Merge?"));
        hub.reply(answered, "5839".into()).unwrap();
        hub.later(put_off, true).unwrap();
        let sent = vec![file("one"), file("two")];
        let document = hub
            .show(&sender(), String::new(), sent, None, None)
            .unwrap();
        hub.read(document).unwrap();
        let before = hub.subscribe().unwrap().borrow().clone();
        drop(hub);

        let hub = open_with(log, files);
        assert_eq!(*hub.subscribe().unwrap().borrow(), before);
        assert_eq!(
            hub.answer_to(&sender(), answered),
            Ok(Answer::Closed {
                reply: Some("5839".into()),
                amended: false,
            })
        );
        assert_eq!(
            hub.answer_to(&sender(), put_off),
            Ok(Answer::Open { later: true })
        );
        assert_eq!(
            hub.answer_to(&sender(), document),
            Ok(Answer::Closed {
                reply: None,
                amended: false
            })
        );
        assert_eq!(
            hub.file(document, 1).unwrap(),
            (FileKind::Text, b"two".to_vec())
        );
        let next = hub.say(&sender(), None, "Back".into(), None, None).unwrap();
        assert!(next > document, "ids continue: {next}");
    }

    fn key(n: u8) -> SendKey {
        SendKey::from_bytes([n; bus::KEY_BYTES])
    }

    /// The facts in the log that say this, by the tag that the log gives them.
    fn logged(log: &MemoryLog, tag: &str) -> usize {
        let facts = log.read().unwrap();
        let line = |fact: &Fact| fact.to_line().unwrap();
        let tag = format!(r#"{{"t":"{tag}""#);
        facts
            .iter()
            .filter(|fact| line(fact).contains(&tag))
            .count()
    }

    #[test]
    fn a_send_tried_again_with_its_key_is_recorded_once_also_after_a_restart() {
        let (log, files) = (MemoryLog::default(), MemoryStorage::default());
        let hub = open_with(log.clone(), files.clone());
        let ask = |hub: &Hub, n| {
            let ask = Ask::new(None, "Merge?");
            hub.ask(&sender(), ask, vec![file("one")], Some(key(n)))
                .unwrap()
        };
        let question = ask(&hub, 1);
        assert_eq!(ask(&hub, 1), question);
        drop(hub);

        let hub = open_with(log.clone(), files);
        assert_eq!(ask(&hub, 1), question, "the key is in the log");
        assert_eq!(logged(&log, "Question"), 1);
        assert_ne!(ask(&hub, 2), question, "another key is another send");
        assert_eq!(logged(&log, "Question"), 2);

        let say = || hub.say(&sender(), None, "Up".into(), None, Some(key(3)));
        let said = say().unwrap();
        assert_eq!(say().unwrap(), said);
        let show = || {
            hub.show(
                &sender(),
                String::new(),
                vec![file("a")],
                None,
                Some(key(4)),
            )
        };
        let shown = show().unwrap();
        assert_eq!(show().unwrap(), shown);
        assert_eq!((logged(&log, "Status"), logged(&log, "Document")), (1, 1));

        let message = hub
            .write_to(sender().repo().clone(), "Merge".into())
            .unwrap();
        for _ in 0..2 {
            let reply = hub.reply_from(&sender(), message, "Merged".into(), Some(key(5)));
            reply.unwrap();
            hub.blocked(
                &sender(),
                "Stuck".into(),
                None,
                WaitsOn::Something,
                Some(key(6)),
            )
            .unwrap();
        }
        assert_eq!((logged(&log, "Reply"), logged(&log, "Blocked")), (1, 1));
        let unblocked = || hub.unblocked(&sender(), None, Some(key(7))).unwrap();
        assert!(unblocked());
        assert!(unblocked(), "a try again says that the block ended");
        assert!(!hub.unblocked(&sender(), None, Some(key(8))).unwrap());
        assert_eq!(logged(&log, "Unblocked"), 1);

        let used = hub.say(&sender(), None, "Again".into(), None, Some(key(6)));
        assert!(
            matches!(used, Err(HubError::Refused(Refusal::KeyUsed))),
            "{used:?}"
        );
    }

    fn device(name: &str) -> DeviceName {
        name.to_owned().try_into().unwrap()
    }

    #[test]
    fn a_device_pairs_once_with_the_code_and_survives_a_restart() {
        let log = MemoryLog::default();
        let hub = open(log.clone());
        assert!(matches!(
            hub.pair("ABCDEFGH", device("Phone")),
            Err(HubError::Pair(PairError::Wrong))
        ));
        let code = hub.pairing_code().to_string();
        let mut views = hub.subscribe().unwrap();
        views.mark_unchanged();
        let token = hub.pair(&code, device("Phone")).unwrap();
        assert!(views.has_changed().unwrap());
        assert!(matches!(
            hub.pair(&code, device("Tablet")),
            Err(HubError::Pair(PairError::Spent))
        ));
        let phone = hub.admit_device(&token).unwrap();
        let shown = serde_json::to_string(&*view(&hub)).unwrap();
        assert!(shown.contains(r#""devices":[{"id":1,"name":"Phone","pairedAt":"21 Dec 11:03"}]"#));
        assert!(!shown.contains(&code), "the code is never in the view");
        let hash = String::from(token.hash());
        assert!(!shown.contains(&hash) && !shown.contains(&token.to_string()));
        drop(hub);

        let hub = open(log.clone());
        assert_eq!(hub.admit_device(&token), Some(phone));
        assert!(hub.is_paired(phone));
        hub.revoke(phone).unwrap();
        assert_eq!(hub.admit_device(&token), None);
        assert!(!hub.is_paired(phone));
        assert!(matches!(hub.revoke(phone), Err(HubError::Device(_))));
        assert_eq!(view(&hub).devices, []);
        drop(hub);
        assert_eq!(open(log).admit_device(&token), None);
    }

    #[test]
    fn what_is_wrong_with_the_network_door_shows_until_it_isnt() {
        let hub = open(MemoryLog::default());
        hub.network_has(Some("the certificate expires 5 Jan 12:00".into()));
        let problem = view(&hub).problem.clone();
        assert_eq!(
            problem.as_deref(),
            Some("the certificate expires 5 Jan 12:00")
        );
        hub.network_has(None);
        assert_eq!(view(&hub).problem, None);
    }

    #[test]
    fn a_pairing_that_cant_be_stored_pairs_nothing() {
        let hub = open(FullLog);
        let code = hub.pairing_code().to_string();
        assert!(matches!(
            hub.pair(&code, device("Phone")),
            Err(HubError::Log(_))
        ));
        assert_eq!(view(&hub).devices, []);
    }

    #[test]
    fn every_change_reaches_a_subscriber() {
        let hub = open(MemoryLog::default());
        let mut views = hub.subscribe().unwrap();
        let mut changed = || {
            let changed = views.has_changed().unwrap();
            views.mark_unchanged();
            changed
        };
        assert!(!changed());
        hub.say(&sender(), None, "Building".into(), None, None)
            .unwrap();
        assert!(changed());
        let question = hub
            .ask(&sender(), Ask::new(None, "Merge?"), vec![], None)
            .unwrap();
        assert!(changed());
        hub.later(question, true).unwrap();
        assert!(changed());
        hub.later(question, true).unwrap();
        assert!(!changed(), "it was put off already");
        hub.reply(question, "Yes".into()).unwrap();
        assert!(changed());
        assert!(hub.reply(question, "No".into()).is_err());
        assert!(!changed(), "a refusal changes nothing");
    }

    /// The sessions `a` and `b` of the repo ludwig, and a clock that `tick` moves.
    fn two_sessions(log: impl Log + 'static) -> (Hub, [Speaker; 2], impl Fn(TimeDelta)) {
        let clock = Arc::new(Mutex::new(now()));
        let read = clock.clone();
        let hub = Hub::open(
            log,
            FileStore::new(MemoryStorage::default()),
            move || *read.lock().unwrap(),
            Utc,
            no_repos(),
            no_sessions(),
            crate::Files::memory(no_issues()),
            crate::Stores::in_memory(),
            vec![],
        );
        let sessions = ["a", "b"].map(session);
        let tick = move |by| *clock.lock().unwrap() += by;
        (hub.unwrap(), sessions, tick)
    }

    #[test]
    fn a_message_is_handed_to_one_session() {
        let (hub, [a, b], _) = two_sessions(MemoryLog::default());
        let next = |to: &Speaker| hub.next_message(to).map(|m| m.id);
        assert_eq!(next(&a), None);
        let one = hub.write_to(a.repo().clone(), "One".into()).unwrap();
        let two = hub.write_to(a.repo().clone(), "Two".into()).unwrap();
        let handed = [next(&a), next(&b), next(&session("c"))];
        assert_eq!(handed, [Some(one), Some(two), None]);
        // As when the reply that handed it was lost.
        assert_eq!([next(&a), next(&b)], [Some(one), Some(two)]);
        hub.take(&a, one).unwrap();
        hub.take(&b, two).unwrap();
        assert!(matches!(
            hub.take(&b, one),
            Err(HubError::Refused(Refusal::AlreadyTaken(_)))
        ));
    }

    #[test]
    fn a_message_that_was_handed_out_but_not_taken_comes_back() {
        for by in [HANDOVER, TimeDelta::hours(-1)] {
            let (hub, [a, b], tick) = two_sessions(MemoryLog::default());
            let id = hub.write_to(a.repo().clone(), "One".into()).unwrap();
            let next = |to: &Speaker| hub.next_message(to).map(|m| m.id);
            assert_eq!(next(&a), Some(id));
            tick(HANDOVER / 2);
            assert_eq!(next(&b), None);
            tick(by);
            assert_eq!(next(&b), Some(id));

            hub.take(&a, id).unwrap();
            tick(HANDOVER);
            assert_eq!([next(&a), next(&b)], [None, None]);
        }
    }

    #[test]
    fn messages_wait_across_a_restart() {
        let log = MemoryLog::default();
        let (hub, [a, b], _) = two_sessions(log.clone());
        let ask = |text: &str| {
            let to = Some(a.repo().clone());
            hub.ask(&b, Ask::new(to, text), vec![], None).unwrap()
        };
        let (taken, handed_out) = (ask("One?"), ask("Two?"));
        hub.next_message(&a).unwrap();
        hub.take(&a, taken).unwrap();
        hub.next_message(&a).unwrap();
        drop(hub);

        let (hub, _, _) = two_sessions(log);
        assert_eq!(hub.unanswered(&a)[0].id, taken);
        assert_eq!(hub.next_message(&a).unwrap().id, handed_out);
        hub.take(&a, handed_out).unwrap();
        hub.reply_from(&a, taken, "Yes".into(), None).unwrap();
        assert_eq!(
            hub.answer_to(&sender(), taken),
            Ok(Answer::Answered {
                by: a.repo().clone(),
                proven: false,
                reply: "Yes".into()
            })
        );
    }

    #[test]
    fn files_come_back_as_they_were_sent_to_those_who_may_have_them() {
        let hub = open(MemoryLog::default());
        let files = vec![file("one"), file("two")];
        let ask = hub.ask(
            &sender(),
            Ask::new(Some(name("utsikt")), "?"),
            files.clone(),
            None,
        );
        let id = ask.unwrap();
        assert_eq!(hub.files(&sender(), id).unwrap(), files);
        let mdma = Sender {
            repo: name("mdma"),
            ..claim("session-m")
        };
        let mdma = hub.admit(&Door::Of(name("mdma")), mdma).unwrap();
        assert!(matches!(
            hub.files(&mdma, id),
            Err(HubError::Refused(Refusal::NotAParty { .. }))
        ));
    }

    #[test]
    fn a_door_knows_the_sessions_that_were_heard_from() {
        let hub = open(MemoryLog::default());
        hub.arrive(&session("a")).unwrap();
        let posing = Sender {
            repo: name("utsikt"),
            ..claim("a")
        };
        let door = Door::Of(name("utsikt"));
        assert!(matches!(
            hub.admit(&door, posing),
            Err(HubError::Refused(Refusal::AnothersSession { .. }))
        ));
    }

    #[test]
    fn a_session_that_arrives_makes_its_repo_known() {
        let hub = open(MemoryLog::default());
        assert_eq!(hub.repos(), []);
        hub.arrive(&sender()).unwrap();
        assert_eq!(hub.repos(), [sender().repo().clone()]);
    }

    #[test]
    fn a_failed_write_is_an_error_and_changes_nothing() {
        let log = MemoryLog::default();
        let no_room_for_facts = open(FullLog);
        let no_room_for_files = open_with(log.clone(), FullStorage);
        let ask = |hub: &Hub| hub.ask(&sender(), Ask::new(None, "Merge?"), vec![file("one")], None);
        assert!(matches!(
            ask(&no_room_for_facts),
            Err(HubError::Log(LogError::Broken))
        ));
        assert!(matches!(
            ask(&no_room_for_files),
            Err(HubError::Files(FileStoreError::Write(_)))
        ));
        assert_eq!(log.read().unwrap(), [], "no fact without its file");
        for hub in [no_room_for_facts, no_room_for_files] {
            assert_eq!(hub.subscribe().unwrap().borrow().bus.waiting, []);
            assert!(hub.answer_to(&sender(), "1".parse().unwrap()).is_err());
        }
    }

    #[test]
    fn a_refused_message_stores_no_files() {
        let files = MemoryStorage::default();
        let hub = open_with(MemoryLog::default(), files.clone());
        let refused = hub.ask(&sender(), Ask::new(None, " "), vec![file("one")], None);
        assert!(matches!(
            refused,
            Err(HubError::Refused(Refusal::EmptyText))
        ));
        assert!(files.read(&ContentHash::of(b"one")).is_err());

        let binary = File {
            name: "tool".into(),
            contents: vec![0xff],
        };
        let refused = hub.show(
            &sender(),
            String::new(),
            vec![file("one"), binary],
            None,
            None,
        );
        assert!(matches!(
            refused,
            Err(HubError::Unfit(Unfit::UnknownKind(name))) if name == "tool"
        ));
        assert!(files.read(&ContentHash::of(b"one")).is_err());
    }

    #[test]
    fn closing_ends_the_subscriptions() {
        let hub = open(MemoryLog::default());
        let views = hub.subscribe().unwrap();
        hub.close();
        assert!(views.has_changed().is_err());
        assert!(hub.subscribe().is_none());
    }

    fn name(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    fn repo(of: &str, memory: Bytes) -> Repo {
        let dir = format!("/projects/{of}").into();
        let name = name(of);
        Repo {
            name,
            dir,
            read: vec![],
            memory,
            ssh: vec![],
            color: None,
            commands: Default::default(),
        }
    }

    /// A hub that manages ludwig and utsikt, and their units. It has looked once.
    fn managing() -> (Hub, MemoryUnits) {
        let units = MemoryUnits::new(now);
        let hub = with_units(MemoryLog::default(), units.clone());
        hub.refresh();
        (hub, units)
    }

    fn with_units(log: MemoryLog, units: impl Units + 'static) -> Hub {
        let repos = ["ludwig", "utsikt"].map(|n| repo(n, Bytes::gb(8)));
        let runner = Runner::new(repos.into(), units);
        let files = FileStore::new(MemoryStorage::default());
        let issues = no_issues();
        Hub::open(
            log,
            files,
            now,
            Utc,
            runner,
            no_sessions(),
            crate::Files::memory(issues),
            crate::Stores::in_memory(),
            vec![],
        )
        .unwrap()
    }

    fn view(hub: &Hub) -> Arc<View> {
        hub.subscribe().unwrap().borrow().clone()
    }

    #[test]
    fn the_log_and_the_runs_become_the_sample_view_of_the_contract() {
        let read = |path: &str| {
            let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
            std::fs::read_to_string(format!("{root}/{path}")).unwrap()
        };
        let sample: serde_json::Value =
            serde_json::from_str(&read("page/web/tests/view.json")).unwrap();
        let mut log = MemoryLog::default();
        let ended = session("session-d");
        let noon = "2026-12-21T11:00:00Z".parse().unwrap();
        log.append(&Bus::default().arrive(&ended, noon)).unwrap();
        let logs = ["old", "new", "issues", "parts", "amended"];
        let logs = logs.map(|log| format!("bus/tests/{log}.jsonl"));
        for file in logs {
            // In the sample, Ludwig started the session of ludwig, and nobody that of mdma.
            let lines = read(&file);
            let facts = lines.lines().map(|line| {
                let started = line.starts_with(r#"["session-a""#);
                let by = if started { "started" } else { "session" };
                let line = line.replace(r#""session","Assert""#, &format!(r#""{by}","Assert""#));
                about_the_overview(Fact::from_line(&line).unwrap())
            });
            log.append(&facts.collect::<Vec<_>>()).unwrap();
        }

        let started = || "2026-12-21T11:01:00Z".parse().unwrap();
        let units = MemoryUnits::new(started);
        let [ludwig, utsikt, mdma, beacon, kiosk, old] =
            ["ludwig", "utsikt", "mdma", "beacon", "kiosk", "old"].map(name);
        // The run-1 to run-3 of the sample. The last is of a repo that was listed then.
        let before = Runner::new(vec![repo("old", Bytes::gb(4))], units.clone());
        let repos = [
            ("ludwig", 8),
            ("utsikt", 8),
            ("mdma", 16),
            ("beacon", 8),
            ("kiosk", 8),
        ];
        let mut repos = repos.map(|(name, gb)| repo(name, Bytes::gb(gb)));
        repos[2].ssh = vec![repos::Ssh {
            key: "be8e0ad8-d545".parse().unwrap(),
            hosts: vec!["admin@mdma-stage2.local".parse().unwrap()],
            known_hosts: "/home/n/.ssh/known_hosts".into(),
        }];
        // ludwig may run `ci <run>` when the operator says so, and `status` at any time.
        let gh = |args: Vec<repos::Arg>, standing| {
            let (secret, env) = (
                "be8e0ad8-d545".parse().unwrap(),
                "GH_TOKEN".parse().unwrap(),
            );
            let limit = std::time::Duration::from_secs(60);
            repos::Command::for_tests(
                "/nix/store/abc-gh/bin/gh",
                args,
                secret,
                env,
                standing,
                limit,
            )
        };
        let fixed = |arg: &str| repos::Arg::Fixed(arg.into());
        let slot = repos::Arg::Slot {
            label: "run".into(),
            kind: repos::SlotKind::Number,
        };
        repos[0].commands = [
            ("ci", gh(vec![fixed("run"), fixed("view"), slot], false)),
            ("status", gh(vec![fixed("auth"), fixed("status")], true)),
        ]
        .into_iter()
        .map(|(name, command)| (name.parse().unwrap(), command))
        .collect();
        // Beacon wishes for red first, so kiosk gets a color that is still free.
        for at in [3, 4] {
            repos[at].color = Some(palette::Color::Red);
        }
        let sessions = MemorySessions::default();
        let what = Some("permission prompt".into());
        sessions.now_run(listed(vec![
            running("session-c", "utsikt", Doing::Idle),
            running("session-e", "kiosk", None),
            running("session-b", "mdma", Doing::Waiting { what }),
            running("session-a", "ludwig", Doing::Working),
        ]));
        let issues = MemoryFiles::default();
        let doing = |title: &str| format!("---\nstatus: doing\n---\n\n# {title}\n");
        let open = |title: &str| format!("---\nstatus: open\n---\n\n# {title}\n");
        let readme = ("README.md", "# Local issues\n");
        let done = (
            "0001-bus.md",
            "---\nstatus: done\nroadmap: bus\n---\n\n# Kick bike bus\n",
        );
        let overview = doing("Overview of decks and cards").replace(
            "status: doing\n",
            "status: doing\ngoal: spec::DecksShowWork\nroadmap: decks\n",
        ) + "\nOne deck per repo.\n\nA card <b>per</b> issue.\n";
        let measure = "---\nstatus: open\nneeds: [1]\nroadmap: phones\n---\n\n# Measure sessions opened by hand\n";
        let dropped =
            "---\nstatus: dropped\nwhy: serves no section\nroadmap: decks\n---\n\n# Old cards\n";
        let files = [
            readme,
            done,
            ("0013-x.md", &overview),
            ("0020-y.md", measure),
            ("0021-z.md", dropped),
        ];
        issues.put("/projects/ludwig/issues", &files);
        issues.put(
            "/projects/utsikt/issues",
            &[("0008-x.md", &open("Typed events"))],
        );
        let beacon_files = [
            (
                "0001-x.md",
                "---\nstatus: doing\ngoal: spec::Gone\n---\n\n# Measure the memory\n".into(),
            ),
            ("0002-y.md", open("Read the sensors")),
            (
                "0003-z.md",
                "---\nstatus: open\nneeds: [2, utsikt#8, mdma#4]\n---\n\n# Show the battery\n"
                    .into(),
            ),
        ];
        let beacon_files = beacon_files.each_ref().map(|(n, t)| (*n, t.as_str()));
        issues.put("/projects/beacon/issues", &beacon_files);
        let no_title = ("0007-screen.md", "---\nstatus: open\n---\n");
        issues.put("/projects/kiosk/issues", &[no_title]);
        // ludwig's goals are from a run without a source; beacon's from the run its record
        // is of, and its session works on a goal that it doesn't have. kiosk's can't be read.
        let goals = goals::MemoryFiles::default();
        let ludwig_goals = [
            r#"{"type":"header","format":"mikado-test goals","version":1}"#,
            r#"{"type":"goal","name":"spec::Overview","title":"Overview","rank":1,"parents":[],"subgoals":["spec::DecksShowWork","spec::Bus"],"state":"open","open":3,"failing":["spec::cards_sort"],"prose":"","next":[{"name":"spec::cards_sort","title":"Cards sort","kind":"claim","state":"failing","rank":1}]}"#,
            r#"{"type":"goal","name":"spec::DecksShowWork","title":"Decks show work","rank":2,"parents":["spec::Overview"],"subgoals":[],"state":"open","open":2,"failing":[],"prose":"","next":[{"name":"spec::a_deck_per_repo","title":"A deck per repo","kind":"example","state":"todo","rank":2}]}"#,
            r#"{"type":"goal","name":"spec::Bus","title":"Bus","rank":3,"parents":["spec::Overview"],"subgoals":[],"state":"done","open":0,"failing":[],"prose":"","next":[]}"#,
        ]
        .join("\n");
        let record = "mikado-test findings 1\ncrate x 0.1.0\nsource 7c9a\ntarget spec\n\n";
        goals.put(
            "/projects/ludwig",
            &[("spec.goals", &ludwig_goals), ("spec.findings", record)],
        );
        let beacon_goals = [
            r#"{"type":"header","format":"mikado-test goals","version":1,"source":"7c9a"}"#,
            r#"{"type":"goal","name":"spec::Battery","title":"Battery shows","rank":1,"parents":[],"subgoals":[],"state":"open","open":1,"failing":[],"prose":"","next":[]}"#,
        ]
        .join("\n");
        goals.put(
            "/projects/beacon",
            &[("spec.goals", &beacon_goals), ("spec.findings", record)],
        );
        goals.put("/projects/kiosk", &[("spec.goals", "{}\n")]);
        // ludwig's roadmap ties #13 to a section, and #20 to one it doesn't have; kiosk's
        // can't be read.
        let roadmap = roadmap::MemoryFiles::default();
        let plan = "# Ludwig\n\n## Decks show work {#decks}\n\n## The bus {#bus}\n";
        roadmap.put("/projects/ludwig", plan);
        roadmap.put("/projects/kiosk", "## Screen\n");
        let hub = Hub::open(
            log,
            FileStore::new(MemoryStorage::default()),
            now,
            chrono::FixedOffset::east_opt(3600).unwrap(),
            Runner::new(repos.into(), units.clone()),
            watching(sessions.clone()),
            crate::Files::memory(issues)
                .with_goals(goals)
                .with_roadmap(roadmap),
            crate::Stores::in_memory(),
            vec!["line 9: there is no directory /projects/gone".into()],
        )
        .unwrap()
        .with_errands(
            errand::MemoryErrands::default().then(Ok((0, b"Logged in".to_vec()))),
            secrets::MemorySecrets::default().with(
                &ludwig,
                &"be8e0ad8-d545".parse().unwrap(),
                b"ghp_SampleT0ken",
            ),
            |job| job(),
        );
        // The repos and Ludwig's data are on the home disk, and /nix on the root disk;
        // mdma's build fills its checkout, and a file in it can't be read.
        let disks = disk::MemoryDisks::default();
        let space = |device, mount: &str, free, size| disk::Space {
            device,
            mount: mount.into(),
            free: Bytes(free),
            size: Bytes::gb(size),
        };
        let at_home =
            ["ludwig", "utsikt", "mdma", "beacon", "kiosk"].map(|of| format!("/projects/{of}"));
        for place in at_home.iter().map(String::as_str).chain(["/data/ludwig"]) {
            disks.has(place, Ok(space(1, "/home", 51 << 30, 324)));
        }
        disks.has("/nix", Ok(space(2, "/", 36 << 30, 118)));
        let tally = |total: u64, builds: u64, worktrees: &[u64], unreadable| disk::Tally {
            total: Bytes::gb(total),
            builds: Bytes::gb(builds),
            worktrees: worktrees
                .iter()
                .enumerate()
                .map(|(n, gb)| {
                    (
                        format!("/projects/x/.claude/worktrees/{n}").into(),
                        Bytes::gb(*gb),
                    )
                })
                .collect(),
            unreadable,
        };
        disks.takes("/projects/ludwig", Ok(tally(62, 2, &[20, 20, 18], 0)));
        disks.takes("/projects/mdma", Ok(tally(85, 80, &[], 1)));
        disks.takes("/data/ludwig/homes/mdma", Ok(tally(3, 0, &[], 0)));
        let data = std::path::PathBuf::from("/data/ludwig");
        let watched = Watched {
            instance: runner::Instance::new(&data, std::path::Path::new("/run/user/1000")),
            data,
            nix: Some("/nix".into()),
            warn: Bytes::gb(20),
        };
        let hub = hub.with_disks(disks, watched);
        // mdma has a release to push, with a hook that a session could have written; beacon
        // was never pushed; the others have pushed all.
        let refs = ::pushes::MemoryRefs::default();
        for of in ["ludwig", "utsikt", "mdma", "beacon", "kiosk"] {
            let dir = std::path::PathBuf::from(format!("/projects/{of}"));
            let base = refs.commit(&dir, &[]);
            refs.remote(&dir, "origin")
                .head(&dir, "develop", &base, None);
            if of != "beacon" {
                refs.tracking(&dir, "origin/develop", &base);
                refs.tracking(&dir, "origin/master", &base);
            }
            if of == "mdma" {
                let develop = refs.commits(&dir, &base, ::pushes::Commits(3));
                let master = refs.commit(&dir, &[&base]);
                refs.head(&dir, "develop", &develop, None);
                refs.head(&dir, "master", &master, None);
                refs.tag(&dir, "0.69.1", &master);
                refs.file(&dir, "hooks/pre-push");
                refs.setting(&dir, "remote.origin.url", "git@github.com:n/mdma.git");
            }
        }
        let hub = hub.with_pushes(refs);
        for name in [&ludwig, &mdma] {
            hub.0.runner.start(name, Conversation::New).unwrap();
        }
        before.start(&old, Conversation::New).unwrap();
        units.is_not_isolated(&old);
        for (name, memory, processes) in [(&ludwig, 1_290_000_000, 14), (&old, 320 << 20, 5)] {
            let memory = Bytes(memory);
            units.uses(
                name,
                Usage {
                    memory,
                    processes,
                    ..Usage::default()
                },
            );
        }
        let failed = Run::Failed {
            at: Some("2026-12-21T11:10:00Z".parse().unwrap()),
            why: Why::OutOfMemory(Memory::Own),
            begun: Some(runner::Begun {
                conversation: Conversation::New,
                at: "2026-12-21T11:09:30Z".parse().unwrap(),
            }),
            last: runner::Last(
                [
                    "Compiling mdma v0.1.0",
                    "<script>alert(1)</script> [x](y) **b**",
                    "Killed",
                ]
                .map(str::to_owned)
                .into(),
            ),
        };
        units.becomes(&mdma, failed);
        units.becomes(&kiosk, Run::LeftBehind { processes: 2 });
        let no_limit = "systemctl gave MemoryMax as \"\"";
        units.hide(&beacon, Some(UnitsError(no_limit.into())));
        hub.refresh();
        units.hide(&utsikt, Some(UnitsError("no answer".into())));
        hub.refresh();
        hub.refresh_sessions();
        hub.refresh_issues();
        hub.look_at_space();
        hub.measure_sizes();
        hub.refresh_pushes();
        // A session of utsikt waits in `ludwig inbox`, and one of ludwig says what it does and
        // waits for its answer to 3.
        let of = |repo: &RepoName, id: &str| {
            let claim = Sender {
                repo: repo.clone(),
                ..claim(id)
            };
            hub.admit(&Door::Of(repo.clone()), claim).unwrap()
        };
        hub.next_message(&of(&utsikt, "session-c"));
        let probing = "Writing the probe".into();
        hub.doing(&of(&ludwig, "session-a"), probing).unwrap();
        let overview = "13".parse().unwrap();
        hub.on_issue(&of(&ludwig, "session-a"), None, overview, None)
            .unwrap();
        hub.answer_to(&of(&ludwig, "session-a"), "3".parse().unwrap())
            .unwrap();
        // Ludwig ran `status` for ludwig, which asks to run `ci 4021`.
        let ludwig_session = Sender {
            id: "session-a".parse().unwrap(),
            dir: "/home/nannette/projects/ludwig".into(),
            repo: ludwig.clone(),
        };
        let ludwig_session = hub
            .admit(&Door::Of(ludwig.clone()), ludwig_session)
            .unwrap();
        hub.run(&ludwig_session, "status", vec![]).unwrap();
        hub.run(&ludwig_session, "ci", vec!["4021".into()]).unwrap();
        // A phone is paired; a tablet was, and is revoked.
        for device in ["Tablet", "Phone"] {
            let code = hub.pairing_code().to_string();
            hub.pair(&code, device.to_owned().try_into().unwrap())
                .unwrap();
        }
        hub.revoke("1".parse().unwrap()).unwrap();

        let shown = serde_json::to_value(&*view(&hub)).unwrap();
        assert_eq!(shown, sample);
        let text = shown.to_string();
        assert!(!text.contains("be8e0ad8") && !text.contains("known_hosts"));
        assert!(!text.contains("ghp_SampleT0ken") && !text.contains("Logged in"));
    }

    /// In the sample, the question 3 to the operator and the question 7 to mdma are about
    /// ludwig's #13, and the question 3 offers two answers.
    fn about_the_overview(fact: Fact) -> Fact {
        let (subject, value, at, source, operation) = fact.into_parts();
        let value = match value {
            bus::Value::Question {
                id,
                text,
                files,
                to,
                issue: None,
                options,
                parts,
                key,
            } if ["3", "7"].contains(&&*id.to_string()) => {
                let offered = ["Yes", "Not yet"].map(str::to_owned).into();
                let offered = bus::Options::new(offered).unwrap();
                bus::Value::Question {
                    id,
                    text,
                    files,
                    issue: Some("13".parse().unwrap()),
                    options: if to.is_none() { offered } else { options },
                    to,
                    parts,
                    key,
                }
            }
            value => value,
        };
        Fact::new(subject, value, at, source, operation)
    }

    #[test]
    fn a_look_at_what_runs_is_sent_only_if_something_shown_changed() {
        let (hub, units) = managing();
        let mut views = hub.subscribe().unwrap();
        let mut changed = || {
            let changed = views.has_changed().unwrap();
            views.mark_unchanged();
            changed
        };
        hub.refresh();
        assert!(!changed());
        hub.start(&name("utsikt"), Conversation::New).unwrap();
        assert!(changed(), "a start shows at once");
        let uses = |mb: u64| {
            let memory = Bytes(mb << 20);
            let processes = 5;
            units.uses(
                &name("utsikt"),
                Usage {
                    memory,
                    processes,
                    ..Usage::default()
                },
            );
            hub.refresh();
        };
        uses(321);
        assert!(changed());
        uses(319);
        assert!(!changed(), "it looks the same");
        uses(400);
        assert!(changed());
        let Run::Running { id, .. } = hub.run_of(&name("utsikt")).unwrap() else {
            panic!("it doesn't run");
        };
        hub.stop(&name("utsikt"), &id).unwrap();
        assert!(changed(), "a stop shows at once");
        assert_eq!(hub.run_of(&name("utsikt")).unwrap(), Run::Stopped);
    }

    #[test]
    fn nothing_is_known_until_a_look_succeeds() {
        let units = MemoryUnits::new(now);
        units.fail(Some(UnitsError("no systemd".into())));
        let hub = with_units(MemoryLog::default(), units.clone());
        let unknown = |view: &View| {
            let runs = view.managed.iter().map(|m| (m.run.clone(), m.stale));
            runs.collect::<Vec<_>>() == vec![(RunView::Unknown, false); 2]
        };
        assert!(unknown(&view(&hub)));
        assert_eq!(view(&hub).problem, None);
        hub.refresh();
        assert!(unknown(&view(&hub)));
        assert_eq!(view(&hub).problem.as_deref(), Some("no systemd"));
        units.fail(None);
        hub.refresh();
        assert_eq!(view(&hub).managed[0].run, RunView::Stopped);
        assert_eq!(view(&hub).problem, None);
    }

    #[test]
    fn a_failed_run_shows_its_last_lines_and_whether_a_resume_failed_at_once() {
        let (hub, units) = managing();
        let utsikt = name("utsikt");
        let began = now();
        let failed =
            |conversation: Option<Conversation>, after: Option<i64>, lines: &[&str]| Run::Failed {
                at: after.map(|after| began + TimeDelta::seconds(after)),
                why: Why::ExitCode(1),
                begun: conversation.map(|conversation| runner::Begun {
                    conversation,
                    at: began,
                }),
                last: runner::Last(lines.iter().map(|line| (*line).to_owned()).collect()),
            };
        let shown = |run: Run| {
            units.becomes(&utsikt, run);
            hub.refresh();
            match view(&hub).managed[1].run.clone() {
                RunView::Failed {
                    last,
                    continue_failed,
                    ..
                } => (last, continue_failed),
                other => panic!("{other:?}"),
            }
        };
        let lines = ["No conversation found to continue"];
        let latest = Some(Conversation::Latest);
        let at_once = shown(failed(latest, Some(5), &lines));
        assert_eq!(at_once, (vec![lines[0].to_owned()], true));
        let late = shown(failed(latest, Some(60), &lines));
        assert_eq!(
            late,
            (vec![lines[0].to_owned()], false),
            "it went on for a while"
        );
        let new = shown(failed(Some(Conversation::New), Some(5), &[]));
        assert_eq!(new, (vec![], false), "a new conversation failed");
        let unknown = (vec![], false);
        assert_eq!(shown(failed(None, Some(5), &[])), unknown, "how it began");
        assert_eq!(shown(failed(latest, None, &[])), unknown, "when it ended");

        let json = serde_json::to_value(&view(&hub).managed[1].run).unwrap();
        let keys: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["at", "continueFailed", "last", "state", "why"]);
    }

    #[test]
    fn what_was_last_known_is_stale_until_the_next_good_look() {
        let (hub, units) = managing();
        hub.start(&name("utsikt"), Conversation::New).unwrap();
        let before = view(&hub);
        let stale = |view: &View| view.managed.iter().map(|m| m.stale).collect::<Vec<_>>();
        assert_eq!(stale(&before), [false, false]);

        units.fail(Some(UnitsError("no systemd".into())));
        hub.refresh();
        assert_eq!(stale(&view(&hub)), [true, true]);
        assert_eq!(view(&hub).managed[1].run, before.managed[1].run);
        units.fail(None);
        units.hide(&name("utsikt"), Some(UnitsError("no idea".into())));
        hub.refresh();
        assert_eq!(stale(&view(&hub)), [false, true]);
        assert_eq!(view(&hub).problem.as_deref(), Some("utsikt: no idea"));
        units.hide(&name("utsikt"), None);
        hub.refresh();
        assert_eq!(view(&hub), before);
    }

    #[test]
    fn a_session_of_a_repo_off_the_list_is_shown_until_it_ends() {
        let (hub, units) = managing();
        let before = Runner::new(vec![repo("mdma", Bytes::gb(16))], units.clone());
        before.start(&name("mdma"), Conversation::New).unwrap();
        hub.refresh();
        let mdma = view(&hub).managed[2].clone();
        assert_eq!((mdma.listed, &*mdma.limit), (false, "16 GB"));
        assert_eq!(mdma.dir, "/projects/mdma");
        let listed = ["ludwig", "utsikt"].map(name);
        assert_eq!(hub.need_doors(), [&listed[..], &[name("mdma")]].concat());
        units.fail(Some(UnitsError("no systemd".into())));
        hub.refresh();
        assert_eq!(hub.need_doors().len(), 3, "it may still run");
        units.fail(None);
        let RunView::Running { id, .. } = mdma.run else {
            panic!("{:?}", mdma.run);
        };
        hub.stop(&name("mdma"), &id).unwrap();
        assert_eq!(view(&hub).managed.len(), 2);
        assert_eq!(hub.need_doors(), listed);
        hub.doors_have(vec!["the door of utsikt is stuck".into()]);
        let problem = view(&hub).problem.clone();
        assert_eq!(problem.as_deref(), Some("the door of utsikt is stuck"));
        hub.doors_have(vec![]);
        assert_eq!(view(&hub).problem, None);
    }

    #[test]
    fn what_runs_is_no_fact() {
        let log = MemoryLog::default();
        let hub = with_units(log.clone(), MemoryUnits::new(now));
        hub.start(&name("utsikt"), Conversation::New).unwrap();
        assert_eq!(log.read().unwrap(), []);
    }

    /// Never answers until the test lets it, and says when it is asked.
    struct SlowUnits(Mutex<(mpsc::Sender<()>, Receiver<()>)>);

    impl Units for SlowUnits {
        fn start(&self, _: &Repo, _: Conversation) -> Result<(), UnitsError> {
            Ok(())
        }

        fn stop(&self, _: &RepoName) -> Result<(), UnitsError> {
            Ok(())
        }

        fn list(&self, _: &[Repo]) -> Result<Vec<runner::Found>, UnitsError> {
            let (asked, answer) = &*self.0.lock().unwrap();
            asked.send(()).unwrap();
            answer.recv().unwrap();
            Err(UnitsError("too late".into()))
        }
    }

    #[test]
    fn nothing_else_waits_while_systemd_does_not_answer() {
        let ((asked, was_asked), (answer, answered)) = (channel(), channel());
        let units = SlowUnits(Mutex::new((asked, answered)));
        let hub = with_units(MemoryLog::default(), units);
        std::thread::scope(|scope| {
            scope.spawn(|| hub.refresh());
            was_asked.recv().unwrap();
            let question = hub
                .ask(&sender(), Ask::new(None, "Merge?"), vec![], None)
                .unwrap();
            hub.reply(question, "Yes".into()).unwrap();
            assert!(hub.next_message(&sender()).is_none());
            assert_eq!(view(&hub).bus.history.len(), 1);
            answer.send(()).unwrap();
        });
        assert_eq!(view(&hub).problem.as_deref(), Some("too late"));
    }

    /// Stores what it is given once the test lets it, and says when it is asked.
    struct SlowLog {
        log: MemoryLog,
        asked: mpsc::Sender<()>,
        answer: Receiver<()>,
    }

    impl Log for SlowLog {
        fn read(&self) -> Result<Vec<Fact>, LogError> {
            self.log.read()
        }

        fn append(&mut self, facts: &[Fact]) -> Result<(), LogError> {
            self.asked.send(()).unwrap();
            self.answer.recv().unwrap();
            self.log.append(facts)
        }
    }

    #[test]
    fn a_second_writer_waits_while_one_stores_and_what_changes_nothing_does_not() {
        let ((asked, was_asked), (answer, answered)) = (channel(), channel());
        let slow = SlowLog {
            log: MemoryLog::default(),
            asked,
            answer: answered,
        };
        let hub = open(slow);
        let other = session("session-b");
        std::thread::scope(|scope| {
            // Dropped by a failure, which then ends the store, and the test.
            let answer = answer;
            let arriving = scope.spawn(|| hub.arrive(&sender()));
            was_asked.recv().unwrap();
            answer.send(()).unwrap();
            arriving.join().unwrap().unwrap();

            let asking = scope.spawn(|| hub.ask(&sender(), Ask::new(None, "Merge?"), vec![], None));
            was_asked.recv().unwrap();
            hub.arrive(&sender()).unwrap();
            assert!(!hub.unblocked(&sender(), None, None).unwrap());
            let saying = scope.spawn(|| hub.say(&other, None, "Building".into(), None, None));
            answer.send(()).unwrap();
            assert_eq!(asking.join().unwrap().unwrap(), "1".parse().unwrap());
            was_asked.recv().unwrap();
            assert!(!saying.is_finished(), "it stores after the first");
            answer.send(()).unwrap();
            assert_eq!(saying.join().unwrap().unwrap(), "2".parse().unwrap());
        });
    }

    #[test]
    fn nothing_that_only_reads_waits_while_the_disk_stores_a_fact() {
        let ((asked, was_asked), (answer, answered)) = (channel(), channel());
        let log = MemoryLog::default();
        let slow = SlowLog {
            log: log.clone(),
            asked,
            answer: answered,
        };
        let hub = open(slow);
        std::thread::scope(|scope| {
            // Dropped by a failure, which then ends the store, and the test.
            let answer = answer;
            let asking = scope.spawn(|| hub.ask(&sender(), Ask::new(None, "Merge?"), vec![], None));
            was_asked.recv().unwrap();
            let other = hub.admit(&Door::Shared, claim("session-b")).unwrap();
            assert!(hub.next_message(&other).is_none());
            let first = "1".parse().unwrap();
            assert!(hub.answer_to(&sender(), first).is_err(), "not stored yet");
            assert_eq!(view(&hub).bus.waiting, []);
            answer.send(()).unwrap();
            assert_eq!(asking.join().unwrap().unwrap(), first);
        });
        assert_eq!(view(&hub).bus.waiting.len(), 1);
        assert!(!log.read().unwrap().is_empty());
    }

    fn listed(sessions: Vec<::sessions::Session>) -> Listed {
        Listed {
            sessions,
            unreadable: 0,
        }
    }

    fn running(id: &str, repo: &str, doing: impl Into<Option<Doing>>) -> ::sessions::Session {
        ::sessions::Session {
            id: id.parse().unwrap(),
            dir: format!("/projects/{repo}").into(),
            doing: doing.into(),
        }
    }

    /// A hub that heard from the sessions a, b and c of ludwig, in that order, a minute
    /// apart. Its clock is a minute later than that.
    fn heard_from_three(watch: Watch) -> (Hub, [Speaker; 3]) {
        let (hub, senders, _) = with_clock(watch);
        (hub, senders)
    }

    fn with_clock(watch: Watch) -> (Hub, [Speaker; 3], Arc<Mutex<DateTime<Utc>>>) {
        let clock = Arc::new(Mutex::new(now()));
        let read = clock.clone();
        let files = FileStore::new(MemoryStorage::default());
        let now = move || *read.lock().unwrap();
        let log = MemoryLog::default();
        let issues = no_issues();
        let hub = Hub::open(
            log,
            files,
            now,
            Utc,
            no_repos(),
            watch,
            crate::Files::memory(issues),
            crate::Stores::in_memory(),
            vec![],
        )
        .unwrap();
        let senders = ["a", "b", "c"].map(session);
        for sender in &senders {
            hub.arrive(sender).unwrap();
            *clock.lock().unwrap() += TimeDelta::minutes(1);
        }
        (hub, senders, clock)
    }

    fn activities(hub: &Hub) -> Vec<(String, Activity)> {
        let view = view(hub);
        let sessions = view.bus.sessions.iter();
        let shown = sessions.map(|s| (s.id.clone().into(), s.activity.clone()));
        shown.collect()
    }

    fn shown<const N: usize>(expected: [(&str, Activity); N]) -> Vec<(String, Activity)> {
        expected.map(|(id, activity)| (id.into(), activity)).into()
    }

    #[test]
    fn what_a_session_does_is_never_stored() {
        let log = MemoryLog::default();
        let hub = open(log.clone());
        hub.arrive(&sender()).unwrap();
        let facts = log.read().unwrap().len();
        hub.doing(&sender(), "Writing the guide".into()).unwrap();
        assert!(view(&hub).decks[0].doing.is_some());
        assert_eq!(log.read().unwrap().len(), facts);
        drop(hub);
        assert_eq!(view(&open(log)).decks[0].doing, None);
    }

    fn doing_of(hub: &Hub, repo: &str) -> Option<(String, bool)> {
        let decks = view(hub).decks.clone();
        let deck = decks.into_iter().find(|deck| deck.repo == name(repo));
        deck.and_then(|deck| deck.doing)
            .map(|now| (now.text, now.proven))
    }

    #[test]
    fn what_an_unproven_session_said_is_dropped_after_half_an_hour_unheard() {
        let (hub, [a, b, c], clock) = with_clock(no_sessions());
        let tick = |by| *clock.lock().unwrap() += by;
        let proven = hub.admit(
            &Door::Of(name("utsikt")),
            Sender {
                repo: name("utsikt"),
                ..claim("session-u")
            },
        );
        let proven = proven.unwrap();
        hub.arrive(&proven).unwrap();
        hub.doing(&proven, "Proven".into()).unwrap();
        hub.doing(&c, "Silent".into()).unwrap();
        let second = TimeDelta::seconds(1);
        tick(second);
        hub.doing(&a, "Polling".into()).unwrap();
        hub.doing(&b, "Asking".into()).unwrap();
        let question = hub.ask(&b, Ask::new(None, "?"), vec![], None).unwrap();
        let ludwig = |hub: &Hub| doing_of(hub, "ludwig").map(|(text, _)| text);
        tick(UNHEARD - second);
        hub.refresh();
        assert_eq!(ludwig(&hub), Some("Asking".into()));
        tick(second);
        hub.refresh();
        assert_eq!(
            ludwig(&hub),
            Some("Asking".into()),
            "c is gone, b just asked"
        );
        tick(second);
        hub.next_message(&a);
        hub.answer_to(&b, question).unwrap();
        tick(UNHEARD);
        hub.refresh();
        assert_eq!(ludwig(&hub), Some("Asking".into()), "both polled");
        hub.say(&b, None, "Asked".into(), None, None).unwrap();
        assert_eq!(ludwig(&hub), Some("Polling".into()), "a is still there");
        tick(second);
        hub.refresh();
        assert_eq!(ludwig(&hub), None);
        assert_eq!(
            doing_of(&hub, "utsikt"),
            Some(("Proven".into(), true)),
            "proven"
        );
    }

    #[test]
    fn a_claim_never_replaces_or_ends_what_a_proven_session_does() {
        let hub = open(MemoryLog::default());
        let door = Door::Of(name("ludwig"));
        let proven = hub.admit(&door, claim("session-a")).unwrap();
        hub.doing(&proven, "Writing".into()).unwrap();
        let claimed = sender();
        let refused = hub.doing(&claimed, "Nothing".into());
        assert!(matches!(refused, Err(HubError::Doing(DoingError::Proven))));
        hub.say(&claimed, None, "Done".into(), None, None).unwrap();
        hub.blocked(
            &claimed,
            "No network".into(),
            None,
            WaitsOn::Something,
            None,
        )
        .unwrap();
        assert_eq!(doing_of(&hub, "ludwig"), Some(("Writing".into(), true)));
        hub.doing(&proven, "Testing".into()).unwrap();
        assert_eq!(doing_of(&hub, "ludwig"), Some(("Testing".into(), true)));
        hub.say(&proven, None, "Tested".into(), None, None).unwrap();
        assert_eq!(doing_of(&hub, "ludwig"), None);
    }

    #[test]
    fn a_session_that_claude_code_shows_idle_after_it_said_what_it_does_does_nothing() {
        let sessions = MemorySessions::default();
        let (hub, [a, _, _], clock) = with_clock(watching(sessions.clone()));
        let tick = |by| *clock.lock().unwrap() += by;
        sessions.now_run(listed(vec![running("a", "ludwig", Doing::Idle)]));
        hub.refresh_sessions();
        hub.doing(&a, "Writing".into()).unwrap();
        assert!(doing_of(&hub, "ludwig").is_some(), "idle at a look before");
        hub.next_message(&a);
        assert!(doing_of(&hub, "ludwig").is_some(), "an inbox is no idle");
        tick(TimeDelta::seconds(1));
        sessions.now_run(listed(vec![running("a", "ludwig", Doing::Working)]));
        hub.refresh_sessions();
        assert!(doing_of(&hub, "ludwig").is_some());
        let waiting = Doing::Waiting { what: None };
        sessions.now_run(listed(vec![running("a", "ludwig", waiting)]));
        hub.refresh_sessions();
        assert!(
            doing_of(&hub, "ludwig").is_some(),
            "a prompt in the middle of it"
        );
        sessions.now_run(listed(vec![running("a", "ludwig", Doing::Idle)]));
        hub.refresh_sessions();
        assert_eq!(doing_of(&hub, "ludwig"), None);
        sessions.now_run(listed(vec![running("a", "ludwig", Doing::Working)]));
        hub.refresh_sessions();
        assert_eq!(doing_of(&hub, "ludwig"), None, "dropped, not hidden");
    }

    #[test]
    fn a_deck_shows_what_its_latest_session_does_until_a_status_a_block_or_the_end() {
        let sessions = MemorySessions::default();
        let (hub, [a, b, _], clock) = with_clock(watching(sessions.clone()));
        let tick = |minutes| *clock.lock().unwrap() += TimeDelta::minutes(minutes);
        let doing = |hub: &Hub| {
            let decks = view(hub).decks.clone();
            let deck = decks.into_iter().find(|deck| deck.repo == name("ludwig"));
            let now = deck.and_then(|deck| deck.doing);
            now.map(|now| (now.text, now.minutes, now.proven))
        };
        let said = |text: &str, minutes| Some((text.to_owned(), minutes, false));
        assert_eq!(doing(&hub), None);
        assert!(matches!(
            hub.doing(&a, " ".into()),
            Err(HubError::Doing(DoingError::Empty))
        ));
        hub.doing(&a, "Writing the guide".into()).unwrap();
        tick(3);
        assert_eq!(doing(&hub), said("Writing the guide", 3));
        hub.doing(&b, "Testing".into()).unwrap();
        assert_eq!(doing(&hub), said("Testing", 0), "the latest");
        hub.say(&b, Some(name("utsikt")), "Hi".into(), None, None)
            .unwrap();
        assert_eq!(doing(&hub), said("Testing", 0), "not a status");
        hub.say(&b, None, "Tested".into(), None, None).unwrap();
        assert_eq!(doing(&hub), said("Writing the guide", 3));
        hub.blocked(&a, "No network".into(), None, WaitsOn::Something, None)
            .unwrap();
        assert_eq!(doing(&hub), None);

        hub.doing(&a, "Waiting for the network".into()).unwrap();
        tick(1);
        sessions.now_run(listed(vec![running("a", "ludwig", Doing::Working)]));
        hub.refresh_sessions();
        assert_eq!(doing(&hub), said("Waiting for the network", 1));
        sessions.now_run(listed(vec![]));
        hub.refresh_sessions();
        assert_eq!(doing(&hub), None, "a ended");
        sessions.now_run(listed(vec![running("a", "ludwig", Doing::Working)]));
        hub.refresh_sessions();
        assert_eq!(doing(&hub), None, "forgotten once it ended");
    }

    #[test]
    fn running_sessions_come_first_and_the_silent_ones_among_them_last() {
        let sessions = MemorySessions::default();
        let (hub, _) = heard_from_three(watching(sessions.clone()));
        let unknown = ["c", "b", "a"].map(|id| (id, Activity::Unknown { ran: false }));
        assert_eq!(activities(&hub), shown(unknown), "nobody has looked yet");
        assert_eq!(view(&hub).problem, None);

        let waiting = Doing::Waiting { what: None };
        sessions.now_run(listed(vec![
            running("z", "utsikt", None),
            running("y", "mdma", Doing::Working),
            running("a", "ludwig", waiting),
            running("b", "ludwig", Doing::Idle),
        ]));
        hub.refresh_sessions();
        let expected = shown([
            ("b", Activity::Runs(Doing::Idle)),
            ("a", Activity::Runs(Doing::Waiting { what: None })),
            ("y", Activity::Runs(Doing::Working)),
            ("z", Activity::Unknown { ran: true }),
            ("c", Activity::Ended),
        ]);
        assert_eq!(activities(&hub), expected);
        let silent = view(&hub).bus.sessions[2].clone();
        assert_eq!((&*silent.name, &*silent.dir), ("mdma", "/projects/mdma"));
        assert_eq!((silent.last_seen, silent.status), (None, None));
        assert_eq!(view(&hub).bus.repos.len(), 1, "it was not heard from");
    }

    #[test]
    fn a_failed_look_makes_every_session_unknown_and_none_ended() {
        let sessions = MemorySessions::default();
        let (hub, _) = heard_from_three(watching(sessions.clone()));
        sessions.now_run(listed(vec![
            running("a", "ludwig", Doing::Working),
            running("z", "utsikt", Doing::Idle),
        ]));
        hub.refresh_sessions();
        let before = view(&hub);
        sessions.fail(Some(SessionsError("no answer".into())));
        hub.refresh_sessions();
        let unknown = [("a", true), ("z", true), ("c", false), ("b", false)];
        let unknown = unknown.map(|(id, ran)| (id, Activity::Unknown { ran }));
        assert_eq!(activities(&hub), shown(unknown));
        let why = "cannot tell which sessions run: no answer";
        assert_eq!(view(&hub).problem.as_deref(), Some(why));
        sessions.fail(None);
        hub.refresh_sessions();
        assert_eq!(view(&hub), before);
    }

    #[test]
    fn a_session_has_not_ended_when_one_that_runs_cannot_be_told_apart() {
        let sessions = MemorySessions::default();
        let (hub, _) = heard_from_three(watching(sessions.clone()));
        sessions.now_run(Listed {
            unreadable: 1,
            ..listed(vec![running("a", "ludwig", Doing::Working)])
        });
        hub.refresh_sessions();
        let expected = [
            ("a", Activity::Runs(Doing::Working)),
            ("c", Activity::Unknown { ran: false }),
            ("b", Activity::Unknown { ran: false }),
        ];
        assert_eq!(activities(&hub), shown(expected));
        let problem = view(&hub).problem.clone().unwrap();
        assert!(problem.starts_with("cannot tell which sessions ended"));
    }

    #[test]
    fn a_session_that_speaks_after_a_look_has_not_ended() {
        let sessions = MemorySessions::default();
        let (hub, [a, ..]) = heard_from_three(watching(sessions.clone()));
        hub.refresh_sessions();
        let ended = ["c", "b", "a"].map(|id| (id, Activity::Ended));
        assert_eq!(activities(&hub), shown(ended));
        hub.say(&a, None, "Back".into(), None, None).unwrap();
        let expected = [
            ("a", Activity::Unknown { ran: false }),
            ("c", Activity::Ended),
            ("b", Activity::Ended),
        ];
        assert_eq!(activities(&hub), shown(expected));
    }

    #[test]
    fn a_look_at_the_sessions_is_sent_only_if_something_shown_changed() {
        let log = MemoryLog::default();
        let sessions = MemorySessions::default();
        let files = FileStore::new(MemoryStorage::default());
        let watch = watching(sessions.clone());
        let (repos, issues) = (no_repos(), no_issues());
        let hub = Hub::open(
            log.clone(),
            files,
            now,
            Utc,
            repos,
            watch,
            crate::Files::memory(issues),
            crate::Stores::in_memory(),
            vec![],
        );
        let hub = hub.unwrap();
        let mut views = hub.subscribe().unwrap();
        let mut looked = || {
            hub.refresh_sessions();
            let changed = views.has_changed().unwrap();
            views.mark_unchanged();
            changed
        };
        assert!(!looked());
        let [a, b] = ["a", "b"].map(|id| running(id, "ludwig", Doing::Idle));
        sessions.now_run(listed(vec![a.clone(), b.clone()]));
        assert!(looked());
        assert!(!looked());
        sessions.now_run(listed(vec![b, a.clone()]));
        assert!(!looked(), "only the order in which they are listed differs");
        sessions.now_run(listed(vec![a]));
        assert!(looked());
        assert_eq!(log.read().unwrap(), [], "what runs is no fact");
    }

    #[test]
    fn whoever_comes_back_is_not_shown_an_old_look_as_current() {
        let sessions = MemorySessions::default();
        let (hub, _, clock) = with_clock(watching(sessions.clone()));
        sessions.now_run(listed(vec![running("a", "ludwig", Doing::Working)]));
        hub.refresh_sessions();
        let fresh = activities(&hub);
        *clock.lock().unwrap() += TimeDelta::seconds(9);
        assert_eq!(activities(&hub), fresh);
        *clock.lock().unwrap() += TimeDelta::minutes(9);
        let unknown = [("a", true), ("c", false), ("b", false)];
        let unknown = unknown.map(|(id, ran)| (id, Activity::Unknown { ran }));
        assert_eq!(activities(&hub), shown(unknown));
        assert_eq!(view(&hub).problem, None);
        hub.refresh_sessions();
        assert_eq!(activities(&hub), fresh);
    }

    #[test]
    fn a_look_that_was_given_up_does_not_count_when_it_ends_after_all() {
        let ((asked, was_asked), (answer, answered)) = (channel(), channel());
        let units = SlowUnits(Mutex::new((asked, answered)));
        let hub = with_units(MemoryLog::default(), units);
        std::thread::scope(|scope| {
            scope.spawn(|| hub.refresh());
            was_asked.recv().unwrap();
            hub.give_up_refresh();
            answer.send(()).unwrap();
        });
        let why = "cannot tell what Ludwig runs: the look takes too long";
        assert_eq!(view(&hub).problem.as_deref(), Some(why));

        let ((asked, was_asked), (answer, answered)) = (channel(), channel());
        let sessions = SlowSessions(Mutex::new((asked, answered)));
        let (hub, _) = heard_from_three(watching(sessions));
        std::thread::scope(|scope| {
            scope.spawn(|| hub.refresh_sessions());
            was_asked.recv().unwrap();
            hub.give_up_refresh_sessions();
            answer.send(()).unwrap();
        });
        let why = "cannot tell which sessions run: the look takes too long";
        assert_eq!(view(&hub).problem.as_deref(), Some(why));
    }

    /// Never answers until the test lets it, and says when it is asked.
    struct SlowSessions(Mutex<(mpsc::Sender<()>, Receiver<()>)>);

    impl Sessions for SlowSessions {
        fn list(&self) -> Result<Listed, SessionsError> {
            let (asked, answer) = &*self.0.lock().unwrap();
            asked.send(()).unwrap();
            answer.recv().unwrap();
            Err(SessionsError("too late".into()))
        }
    }

    #[test]
    fn nothing_else_waits_while_claude_code_does_not_answer() {
        let ((asked, was_asked), (answer, answered)) = (channel(), channel());
        let sessions = SlowSessions(Mutex::new((asked, answered)));
        let (hub, [a, ..]) = heard_from_three(watching(sessions));
        std::thread::scope(|scope| {
            scope.spawn(|| hub.refresh_sessions());
            was_asked.recv().unwrap();
            hub.say(&a, None, "Building".into(), None, None).unwrap();
            hub.refresh();
            assert_eq!(view(&hub).bus.history.len(), 1);
            answer.send(()).unwrap();
        });
        let why = "cannot tell which sessions run: too late";
        assert_eq!(view(&hub).problem.as_deref(), Some(why));
    }
}

#[cfg(test)]
mod disks_tests;
#[cfg(test)]
mod drafts_tests;
#[cfg(test)]
mod on_issue_tests;
#[cfg(test)]
mod overview_tests;
#[cfg(test)]
mod pushes_tests;

#[cfg(test)]
mod checks_tests;
#[cfg(test)]
mod run_tests;
#[cfg(test)]
mod told_tests;
