//! A session asks Ludwig to run one of its repo's listed commands with a secret; the
//! operator says yes, unless the list does; Ludwig fetches the secret, runs the command in
//! a box of its own and keeps what it printed for the session. The session never gets the
//! secret, only through its repo's own door, and only that repo's commands.

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::thread;

use bus::{Asked, ErrandId, RepoName, RunOutcome, RunResult, Speaker};
use checkouts::{Branch, CheckoutError, Checkouts, Diff, Export, RepoPath, TreeId};
use errand::{ErrandError, Errands, Ran, Work};
use repos::{BadArgs, Checkout, Command, CommandName, EnvName, Injected};
use secrets::{Keyed, ProjectId, Secret, SecretError, SecretId, Secrets};

use crate::errands::{ANSWER_WITHIN, KEEP_OUTPUT, RunDiff, Stage};
use crate::{Hub, HubError};

/// What a run does, off the hub's lock.
pub type Job = Box<dyn FnOnce() + Send>;

/// Do the job on a thread of its own: what the daemon does.
pub fn on_a_thread(job: Job) {
    thread::spawn(job);
}

/// Why a run was not asked for, or not answered.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RunError {
    #[error(
        "only a session that Ludwig started runs commands, through the socket that only its repo has"
    )]
    NotOwnDoor,
    #[error("the operator's list gives {repo} no command {name}")]
    NoCommand { repo: RepoName, name: String },
    #[error(transparent)]
    BadArgs(#[from] BadArgs),
    #[error("another run is going for {repo}: run {id}; one runs at a time")]
    Going { repo: RepoName, id: ErrandId },
    #[error("the program of {0} has a path that isn't UTF-8")]
    Unprintable(String),
    #[error("there is no run {0}")]
    Unknown(ErrandId),
    #[error("run {id} is not of {repo}")]
    NotOf { id: ErrandId, repo: RepoName },
    #[error(
        "run {0} expired: it was asked {minutes} minutes ago or more, and nothing ran",
        minutes = ANSWER_WITHIN.num_minutes()
    )]
    Expired(ErrandId),
    #[error("run {0} doesn't wait for an answer")]
    NotWaiting(ErrandId),
    #[error("run {id} can't be approved, only refused: {why}")]
    Unreviewable { id: ErrandId, why: String },
    #[error("{name} runs on files of {repo}'s that Ludwig can't take: {why}")]
    Checkout {
        repo: RepoName,
        name: String,
        why: String,
    },
}

/// What runs the commands, fetches their secrets, and where a run is done.
pub(crate) struct Doers {
    errands: Box<dyn Errands>,
    secrets: Box<dyn Secrets>,
    spawn: Box<dyn Fn(Job) + Send + Sync>,
    /// Where the files that commands run on come from.
    checkouts: Box<dyn Checkouts>,
    /// Where each command's state is kept, in a directory for each repo: outside every
    /// sandbox.
    states: Option<PathBuf>,
}

/// Until the hub is given what runs commands, none runs.
impl Default for Doers {
    fn default() -> Self {
        Self {
            errands: Box::new(Unable),
            secrets: Box::new(Unable),
            spawn: Box::new(on_a_thread),
            checkouts: Box::new(Unable),
            states: None,
        }
    }
}

struct Unable;

const UNABLE: &str = "this Ludwig runs no commands";

impl Errands for Unable {
    fn run(&self, _: errand::Job) -> Result<Ran, ErrandError> {
        Err(ErrandError::NotRun(UNABLE.into()))
    }
}

impl Checkouts for Unable {
    fn tree(&self, _: &Path, _: &Branch, _: &[RepoPath]) -> Result<TreeId, CheckoutError> {
        Err(CheckoutError::Git(UNABLE.into()))
    }

    fn export(&self, _: &Path, _: &TreeId) -> Result<Export, CheckoutError> {
        Err(CheckoutError::Git(UNABLE.into()))
    }

    fn diff(&self, _: &Path, _: Option<&TreeId>, _: &TreeId) -> Result<Diff, CheckoutError> {
        Err(CheckoutError::Git(UNABLE.into()))
    }
}

impl Secrets for Unable {
    fn fetch(&self, repo: &RepoName, _: &SecretId) -> Result<Secret, SecretError> {
        let (repo, why) = (repo.clone(), UNABLE.into());
        Err(SecretError::Fetch { repo, why })
    }

    fn project(&self, repo: &RepoName, _: &ProjectId) -> Result<Vec<Keyed>, SecretError> {
        let (repo, why) = (repo.clone(), UNABLE.into());
        Err(SecretError::Fetch { repo, why })
    }
}

impl Hub {
    /// Run the commands that sessions ask for with `errands`, their secrets from `secrets`,
    /// each run as a job that `spawn` does: [`on_a_thread`] in the daemon. Only before the
    /// hub is cloned.
    pub fn with_errands(
        mut self,
        errands: impl Errands + 'static,
        secrets: impl Secrets + 'static,
        spawn: impl Fn(Job) + Send + Sync + 'static,
    ) -> Self {
        let shared = std::sync::Arc::get_mut(&mut self.0);
        let shared = shared.expect("the hub is given its errands before it is shared");
        shared.doers.errands = Box::new(errands);
        shared.doers.secrets = Box::new(secrets);
        shared.doers.spawn = Box::new(spawn);
        self
    }

    /// Take the files that commands run on from `checkouts`, and keep their state in
    /// `states`. Only before the hub is cloned.
    pub fn with_checkouts(mut self, checkouts: impl Checkouts + 'static, states: PathBuf) -> Self {
        let shared = std::sync::Arc::get_mut(&mut self.0);
        let shared = shared.expect("the hub is given its checkouts before it is shared");
        shared.doers.checkouts = Box::new(checkouts);
        shared.doers.states = Some(states);
        self
    }

    /// Ask for a run of the command `name` of the speaker's repo, with `values` in its
    /// slots. A standing command begins at once, unless it runs on files whose tree the
    /// operator hasn't approved for it; any other waits for him, with what changed in its
    /// files since the tree he last approved.
    pub fn run(
        &self,
        speaker: &Speaker,
        name: &str,
        values: Vec<String>,
    ) -> Result<ErrandId, HubError> {
        if !speaker.is_proven() {
            return Err(RunError::NotOwnDoor.into());
        }
        let repo = speaker.repo();
        let no_command = || RunError::NoCommand {
            repo: repo.clone(),
            name: name.to_owned(),
        };
        let command = self.command(repo, name).ok_or_else(no_command)?;
        let bound = command.bind(values).map_err(RunError::from)?;
        let program = bound.program().to_str();
        let program = program.ok_or_else(|| RunError::Unprintable(name.to_owned()))?;
        let argv = [program.to_owned()]
            .into_iter()
            .chain(bound.args().to_vec());
        let tree = self.tree(repo, name, command)?;
        let last = tree.as_ref().and_then(|_| {
            let owner = self.owner();
            owner.errands.last_approved(repo, name).map(str::to_owned)
        });
        let approved = |tree: &TreeId| last.as_deref() == Some(tree.as_str());
        let free = command.standing() && tree.as_ref().is_none_or(approved);
        let diff = match &tree {
            Some(tree) if !free => Some(self.diff(repo, last.as_deref(), tree)),
            _ => None,
        };
        let id = {
            let mut owner = self.writing();
            let now = (owner.now)();
            if let Some(id) = owner.errands.going(repo, now) {
                return Err(RunError::Going {
                    repo: repo.clone(),
                    id,
                }
                .into());
            }
            let id = owner.errands.next_id();
            let asked = Asked {
                id,
                repo: repo.clone(),
                name: name.to_owned(),
                argv: argv.collect(),
                standing: free,
                tree: tree.as_ref().map(TreeId::to_string),
            };
            let facts = owner.bus.run_asked(speaker, asked, now);
            // Shown with the run's card, which the recording publishes.
            if let Some(diff) = diff {
                owner.errands.show_diff(id, diff);
            }
            if let Err(e) = owner.record(facts) {
                owner.errands.forget_diff(id);
                return Err(e.into());
            }
            id
        };
        if free {
            self.begin(id);
        }
        Ok(id)
    }

    /// The tree of the files that the command runs on, if it runs on a checkout.
    fn tree(
        &self,
        repo: &RepoName,
        name: &str,
        command: &Command,
    ) -> Result<Option<TreeId>, RunError> {
        let Some(checkout) = command.checkout() else {
            return Ok(None);
        };
        let failed = |why: String| RunError::Checkout {
            repo: repo.clone(),
            name: name.to_owned(),
            why,
        };
        let dir = self
            .dir(repo)
            .ok_or_else(|| failed("it is not listed".into()))?;
        let checkouts = &self.0.doers.checkouts;
        let tree = checkouts.tree(dir, checkout.branch(), checkout.paths());
        tree.map(Some).map_err(|e| failed(e.to_string()))
    }

    /// What changed from the tree that the operator last approved, if any, to `tree`. If
    /// Ludwig no longer has the files of that tree, all of `tree`, and it says so.
    fn diff(&self, repo: &RepoName, last: Option<&str>, tree: &TreeId) -> RunDiff {
        let since = last.and_then(|last| last.parse::<TreeId>().ok());
        let checkouts = &self.0.doers.checkouts;
        let diff = |since: Option<&TreeId>| match self.dir(repo) {
            Some(dir) => checkouts.diff(dir, since, tree),
            None => Err(CheckoutError::Git("the repo is not listed".into())),
        };
        let (diff, since, note) = match (diff(since.as_ref()), &since) {
            (Err(CheckoutError::Gone(gone)), Some(_)) => {
                let note = format!(
                    "Ludwig no longer has the files of tree {}, which you approved last, so \
                     this is all of it",
                    gone.short()
                );
                (diff(None), None, Some(note))
            }
            (diff, since) => (diff, since.clone(), None),
        };
        let (text, truncated, blocked) = match diff {
            Ok(Diff {
                text,
                truncated: true,
            }) => {
                let why = "the diff is too long to read here whole: list fewer paths";
                (text, true, Some(why.to_owned()))
            }
            Ok(Diff { text, truncated }) => (text, truncated, None),
            Err(e) => (
                String::new(),
                false,
                Some(format!("Ludwig can't show what changed: {e}")),
            ),
        };
        RunDiff {
            tree: tree.short().to_owned(),
            since: since.as_ref().map(|since| since.short().to_owned()),
            text,
            truncated,
            note,
            blocked,
        }
    }

    /// The repo's main checkout, as the operator's list has it.
    fn dir(&self, repo: &RepoName) -> Option<&Path> {
        let listed = self.0.runner.repos().iter().find(|r| r.name == *repo)?;
        Some(&listed.dir)
    }

    /// The operator's yes or no to a run that waits for it.
    pub fn answer_run(&self, id: ErrandId, run: bool) -> Result<(), HubError> {
        {
            let mut owner = self.writing();
            let now = (owner.now)();
            let errand = owner.errands.get(id).ok_or(RunError::Unknown(id))?;
            let session = errand.session.clone();
            match owner.errands.stage(id, now) {
                Some(Stage::Waiting) => {}
                Some(Stage::Expired) => return Err(RunError::Expired(id).into()),
                _ => return Err(RunError::NotWaiting(id).into()),
            }
            // He approves only what he could read whole.
            let blocked = owner.errands.diff_of(id).and_then(|diff| diff.blocked);
            if let (true, Some(why)) = (run, blocked) {
                return Err(RunError::Unreviewable { id, why }.into());
            }
            let fact = owner.bus.run_answered(&session, id, run, now);
            owner.record(vec![fact])?;
        }
        if run {
            self.begin(id);
        }
        Ok(())
    }

    /// Where a run of the speaker's repo stands; what it printed is given once.
    pub fn run_result(&self, speaker: &Speaker, id: ErrandId) -> Result<RunResult, HubError> {
        if !speaker.is_proven() {
            return Err(RunError::NotOwnDoor.into());
        }
        let mut owner = self.owner();
        let now = (owner.now)();
        let errand = owner.errands.get(id).ok_or(RunError::Unknown(id))?;
        if errand.repo != *speaker.repo() {
            let repo = speaker.repo().clone();
            return Err(RunError::NotOf { id, repo }.into());
        }
        let failed = |why: &str| RunResult::Failed(why.to_owned());
        Ok(
            match owner.errands.stage(id, now).ok_or(RunError::Unknown(id))? {
                Stage::Waiting | Stage::Running => RunResult::Open,
                Stage::Ended(RunOutcome::Exit(_)) => match owner.errands.take_output(id, now) {
                    Some(Ran {
                        exit,
                        output,
                        truncated,
                    }) => RunResult::Done {
                        exit,
                        output,
                        truncated,
                    },
                    None => failed(&format!(
                        "the output of run {id} is gone: it is given once, and kept for {} minutes",
                        KEEP_OUTPUT.num_minutes()
                    )),
                },
                Stage::Ended(RunOutcome::TimedOut) => failed(&ErrandError::TimedOut.to_string()),
                Stage::Ended(RunOutcome::Withheld) => failed(&ErrandError::Withheld.to_string()),
                Stage::Ended(RunOutcome::Unchecked) => failed(&ErrandError::Unchecked.to_string()),
                Stage::Ended(RunOutcome::NotRun(why)) => {
                    failed(&ErrandError::NotRun(why.clone()).to_string())
                }
                Stage::Refused => failed("the operator refused to run it"),
                Stage::Expired => failed(&format!(
                    "the operator did not answer within {} minutes, so it did not run",
                    ANSWER_WITHIN.num_minutes()
                )),
                Stage::Unknown => failed("ended unknown: Ludwig restarted"),
                Stage::Unanswered => failed("not run: Ludwig restarted before it was answered"),
                Stage::Lost(why) => failed(&format!(
                    "it ended, but Ludwig could not record how, so its output is dropped: {why}"
                )),
            },
        )
    }

    /// The commands that the operator's list gives the speaker's repo, by name, as the
    /// daemon read it.
    pub fn commands_of(&self, speaker: &Speaker) -> Result<Vec<(CommandName, Command)>, HubError> {
        if !speaker.is_proven() {
            return Err(RunError::NotOwnDoor.into());
        }
        let repos = self.0.runner.repos();
        let listed = repos.iter().find(|r| r.name == *speaker.repo());
        let commands = listed.map(|repo| repo.commands.clone()).unwrap_or_default();
        Ok(commands.into_iter().collect())
    }

    /// The command of the repo on the operator's list, as the daemon read it.
    fn command(&self, repo: &RepoName, name: &str) -> Option<&Command> {
        let name = CommandName::from_str(name).ok()?;
        let listed = self.0.runner.repos().iter().find(|r| r.name == *repo)?;
        listed.commands.get(&name)
    }

    fn begin(&self, id: ErrandId) {
        let hub = self.clone();
        (self.0.doers.spawn)(Box::new(move || hub.carry_out(id)));
    }

    /// Fetch the secret, run the command as it was asked, and record how it ended. Only
    /// the recording waits for the hub's lock.
    fn carry_out(&self, id: ErrandId) {
        let (session, repo, name, argv, tree) = {
            let owner = self.owner();
            let Some(errand) = owner.errands.get(id) else {
                return;
            };
            let (session, repo) = (errand.session.clone(), errand.repo.clone());
            let tree = errand.tree.clone();
            (
                session,
                repo,
                errand.name.clone(),
                errand.argv.clone(),
                tree,
            )
        };
        // A bug in what runs it must not leave the run going for good.
        let carried = std::panic::catch_unwind(AssertUnwindSafe(|| {
            self.carry(&repo, &name, &argv, tree.as_deref())
        }));
        let (outcome, ran) = carried.unwrap_or_else(|_| {
            let why = "Ludwig failed while running it".to_owned();
            (RunOutcome::NotRun(why), None)
        });
        let mut owner = self.writing();
        let now = (owner.now)();
        let fact = owner.bus.run_ended(&session, id, outcome, now);
        match owner.record(vec![fact]) {
            Ok(()) => ran
                .into_iter()
                .for_each(|ran| owner.errands.keep(id, ran, now)),
            Err(e) => owner.errands.lose(id, e.to_string()),
        }
        owner.publish();
    }

    fn carry(
        &self,
        repo: &RepoName,
        name: &str,
        argv: &[String],
        tree: Option<&str>,
    ) -> (RunOutcome, Option<Ran>) {
        let command = self.command(repo, name);
        let (Some(command), Some((program, args))) = (command, argv.split_first()) else {
            let why = "the operator's list no longer has the command".to_owned();
            return (RunOutcome::NotRun(why), None);
        };
        let env = match self.secrets(repo, command) {
            Ok(env) => env,
            Err(why) => return (RunOutcome::NotRun(why), None),
        };
        // Kept until the command has run: the files go with it.
        let export = match self.export(repo, command, tree) {
            Ok(export) => export,
            Err(why) => return (RunOutcome::NotRun(why), None),
        };
        let work = export.as_ref().map(|export| Work {
            dir: export.path().to_owned(),
            // The repo's, which its commands share: a plan sees what an apply left.
            state: keeps_state(command)
                .then_some(self.0.doers.states.as_ref())
                .flatten()
                .map(|states| states.join(repo.to_string())),
        });
        let job = errand::Job {
            program: program.into(),
            args: args.to_vec(),
            env,
            tools: command.tools().to_vec(),
            work,
            limit: command.timeout(),
        };
        let ran = self.0.doers.errands.run(job);
        drop(export);
        match ran {
            Ok(ran) => (RunOutcome::Exit(ran.exit), Some(ran)),
            Err(ErrandError::TimedOut) => (RunOutcome::TimedOut, None),
            Err(ErrandError::Withheld) => (RunOutcome::Withheld, None),
            Err(ErrandError::Unchecked) => (RunOutcome::Unchecked, None),
            Err(ErrandError::NotRun(why)) => (RunOutcome::NotRun(why), None),
        }
    }

    /// The command's secrets, each in its variable: a project's by their keys, as `bws run`
    /// names them.
    fn secrets(
        &self,
        repo: &RepoName,
        command: &Command,
    ) -> Result<Vec<(EnvName, Secret)>, String> {
        let secrets = &self.0.doers.secrets;
        match command.injected() {
            Injected::One { secret, env } => {
                let secret = secrets.fetch(repo, secret).map_err(|e| e.to_string())?;
                Ok(vec![(env.clone(), secret)])
            }
            Injected::Project(project) => {
                let keyed = secrets.project(repo, project).map_err(|e| e.to_string())?;
                let named = keyed.into_iter().map(|Keyed { key, secret }| {
                    let var = EnvName::of_key(&key).map_err(|why| {
                        format!("the project's secret {key:?} can't be a variable: {why}")
                    })?;
                    Ok((var, secret))
                });
                named.collect()
            }
        }
    }

    /// The files that the command runs on, written out, if it runs on a checkout: those of
    /// the tree that was asked for, and maybe approved, never another.
    fn export(
        &self,
        repo: &RepoName,
        command: &Command,
        tree: Option<&str>,
    ) -> Result<Option<Export>, String> {
        if command.checkout().is_none() {
            return Ok(None);
        }
        let tree = tree.ok_or("the run has no tree to run on")?;
        let tree: TreeId = tree
            .parse()
            .map_err(|e: checkouts::BadTreeId| e.to_string())?;
        if keeps_state(command) && self.0.doers.states.is_none() {
            return Err("this Ludwig keeps no state for commands".into());
        }
        let dir = self.dir(repo).ok_or("the repo is no longer listed")?;
        let export = self.0.doers.checkouts.export(dir, &tree);
        export
            .map(Some)
            .map_err(|e| format!("cannot take its files: {e}"))
    }
}

/// Whether the command keeps state from one run to the next.
fn keeps_state(command: &Command) -> bool {
    command.checkout().is_some_and(Checkout::keeps_state)
}
