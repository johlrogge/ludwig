//! A session asks Ludwig to run one of its repo's listed commands with a secret; the
//! operator says yes, unless the list does; Ludwig fetches the secret, runs the command in
//! a box of its own and keeps what it printed for the session. The session never gets the
//! secret, only through its repo's own door, and only that repo's commands.

use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::str::FromStr;
use std::thread;

use bus::{Asked, ErrandId, RepoName, RunOutcome, RunResult, Speaker};
use errand::{ErrandError, Errands, Ran};
use repos::{BadArgs, Command, CommandName};
use secrets::{Keyed, ProjectId, Secret, SecretError, SecretId, Secrets};

use crate::errands::{ANSWER_WITHIN, KEEP_OUTPUT, Stage};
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
}

/// What runs the commands, fetches their secrets, and where a run is done.
pub(crate) struct Doers {
    errands: Box<dyn Errands>,
    secrets: Box<dyn Secrets>,
    spawn: Box<dyn Fn(Job) + Send + Sync>,
}

/// Until the hub is given what runs commands, none runs.
impl Default for Doers {
    fn default() -> Self {
        Self {
            errands: Box::new(Unable),
            secrets: Box::new(Unable),
            spawn: Box::new(on_a_thread),
        }
    }
}

struct Unable;

const UNABLE: &str = "this Ludwig runs no commands";

impl Errands for Unable {
    fn run(
        &self,
        _: &Path,
        _: &[String],
        _: &str,
        _: Secret,
        _: std::time::Duration,
    ) -> Result<Ran, ErrandError> {
        Err(ErrandError::NotRun(UNABLE.into()))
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
        shared.doers = Doers {
            errands: Box::new(errands),
            secrets: Box::new(secrets),
            spawn: Box::new(spawn),
        };
        self
    }

    /// Ask for a run of the command `name` of the speaker's repo, with `values` in its
    /// slots. A standing command begins at once; any other waits for the operator.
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
        let id = {
            let mut owner = self.owner();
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
                standing: command.standing(),
            };
            let facts = owner.bus.run_asked(speaker, asked, now);
            owner.record(facts)?;
            id
        };
        if command.standing() {
            self.begin(id);
        }
        Ok(id)
    }

    /// The operator's yes or no to a run that waits for it.
    pub fn answer_run(&self, id: ErrandId, run: bool) -> Result<(), HubError> {
        {
            let mut owner = self.owner();
            let now = (owner.now)();
            let errand = owner.errands.get(id).ok_or(RunError::Unknown(id))?;
            let session = errand.session.clone();
            match owner.errands.stage(id, now) {
                Some(Stage::Waiting) => {}
                Some(Stage::Expired) => return Err(RunError::Expired(id).into()),
                _ => return Err(RunError::NotWaiting(id).into()),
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
        let (session, repo, name, argv) = {
            let owner = self.owner();
            let Some(errand) = owner.errands.get(id) else {
                return;
            };
            let (session, repo) = (errand.session.clone(), errand.repo.clone());
            (session, repo, errand.name.clone(), errand.argv.clone())
        };
        // A bug in what runs it must not leave the run going for good.
        let carried =
            std::panic::catch_unwind(AssertUnwindSafe(|| self.carry(&repo, &name, &argv)));
        let (outcome, ran) = carried.unwrap_or_else(|_| {
            let why = "Ludwig failed while running it".to_owned();
            (RunOutcome::NotRun(why), None)
        });
        let mut owner = self.owner();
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

    fn carry(&self, repo: &RepoName, name: &str, argv: &[String]) -> (RunOutcome, Option<Ran>) {
        let command = self.command(repo, name);
        let (Some(command), Some((program, args))) = (command, argv.split_first()) else {
            let why = "the operator's list no longer has the command".to_owned();
            return (RunOutcome::NotRun(why), None);
        };
        let Doers {
            errands, secrets, ..
        } = &self.0.doers;
        let secret = match secrets.fetch(repo, command.secret()) {
            Ok(secret) => secret,
            Err(e) => return (RunOutcome::NotRun(e.to_string()), None),
        };
        let env = command.env().as_str();
        match errands.run(Path::new(program), args, env, secret, command.timeout()) {
            Ok(ran) => (RunOutcome::Exit(ran.exit), Some(ran)),
            Err(ErrandError::TimedOut) => (RunOutcome::TimedOut, None),
            Err(ErrandError::Withheld) => (RunOutcome::Withheld, None),
            Err(ErrandError::Unchecked) => (RunOutcome::Unchecked, None),
            Err(ErrandError::NotRun(why)) => (RunOutcome::NotRun(why), None),
        }
    }
}
