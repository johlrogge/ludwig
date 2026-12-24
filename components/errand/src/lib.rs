//! One run of a listed command with one secret, outside the session's sandbox and without
//! the operator's powers: an errand. The command gets the secret in its environment, and
//! nowhere else; the session gets what it printed, unless that holds the secret.
//!
//! The secret is never in an argument, an error or a debug print. Ludwig wipes the copies it
//! makes when they are dropped; that is best effort: the standard library keeps one of its
//! own while it starts the command, and the command and the kernel have theirs.

mod place;
mod withhold;

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use program::CallError;
use repos::{EnvName, RepoPath};
use sandbox::{Errand, Tools};
use secrets::Secret;
use zeroize::Zeroizing;

pub use program::{CAP, MARGIN};

/// What an errand did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    /// Its exit code, or 128 and the signal that ended it.
    pub exit: i32,
    /// What it printed, its errors too, as they came, up to [`CAP`] bytes.
    pub output: Vec<u8>,
    /// Whether it printed more, which was dropped.
    pub truncated: bool,
}

/// Why an errand gave no output. None of it holds the secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ErrandError {
    /// It was killed, with all it started.
    #[error("the command did not end within its time limit, and was stopped")]
    TimedOut,
    /// What it printed held the secret, so none of it is given.
    #[error("the command printed its secret, so its output is withheld")]
    Withheld,
    /// What it printed was cut, and whether the cut split the secret can't be told.
    #[error(
        "its output passed {mib} MiB, and the secret is too long to check across the cut, \
         so the output is withheld",
        mib = CAP >> 20
    )]
    Unchecked,
    #[error("the command did not run: {0}")]
    NotRun(String),
}

/// One run of a command, as it is to run.
#[derive(Debug)]
pub struct Job {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// The secrets, each in its variable.
    pub env: Vec<(EnvName, Secret)>,
    /// The other programs that it runs: their directories are its `PATH`, after its own's.
    pub tools: Vec<PathBuf>,
    /// What it works on, if anything.
    pub work: Option<Work>,
    pub limit: Duration,
}

/// Files that Ludwig wrote for one run, which it sees read-only as its working directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    pub dir: PathBuf,
    pub state: Option<State>,
}

/// What lasts from one run of a command to the next: kept outside every sandbox, and
/// writable in the box at a path of its working directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub at: RepoPath,
    pub kept: PathBuf,
}

/// Runs errands.
pub trait Errands: Send + Sync {
    /// Run the job, for at most its limit.
    fn run(&self, job: Job) -> Result<Ran, ErrandError>;
}

/// Whether the secrets can go in an environment at all: some, each once, none empty, and
/// none with a NUL. Which variables may take a secret is the list's rule:
/// [`repos::EnvName`].
fn check(job: &Job) -> Result<(), ErrandError> {
    let refuse = |why: String| Err(ErrandError::NotRun(why));
    if job.env.is_empty() {
        return refuse("the command has no secret".into());
    }
    for (at, (var, secret)) in job.env.iter().enumerate() {
        if job.env[..at].iter().any(|(had, _)| had == var) {
            return refuse(format!("{var} is given twice"));
        }
        if secret.bytes().is_empty() {
            return refuse(format!("the secret for {var} is empty"));
        }
        if secret.bytes().contains(&0) {
            return refuse(format!(
                "the secret for {var} holds a NUL byte, which no environment can"
            ));
        }
    }
    Ok(())
}

/// What the command printed, given only if it holds none of the secrets. Either way it is
/// wiped from memory unless it is given.
/// What was cut, `beyond` holds the start of, so that a secret that the cut splits is
/// found whole.
fn finish(
    exit: i32,
    mut output: Zeroizing<Vec<u8>>,
    truncated: bool,
    beyond: &[u8],
    secrets: &[(EnvName, Secret)],
) -> Result<Ran, ErrandError> {
    let holds = |(_, secret): &(EnvName, Secret)| match truncated {
        false => Some(withhold::holds(&output, secret.bytes())),
        true => withhold::holds_cut(&output, beyond, MARGIN, secret.bytes()),
    };
    let holds: Vec<Option<bool>> = secrets.iter().map(holds).collect();
    if holds.contains(&Some(true)) {
        return Err(ErrandError::Withheld);
    }
    if holds.contains(&None) {
        return Err(ErrandError::Unchecked);
    }
    let output = std::mem::take(&mut *output);
    Ok(Ran {
        exit,
        output,
        truncated,
    })
}

/// Errands in a box of their own: see [`Errand`].
pub struct BoxedErrands {
    tools: Tools,
}

impl BoxedErrands {
    pub fn new(tools: Tools) -> Self {
        Self { tools }
    }
}

impl Errands for BoxedErrands {
    fn run(&self, job: Job) -> Result<Ran, ErrandError> {
        check(&job)?;
        let not_run = |e: &dyn std::fmt::Display| ErrandError::NotRun(e.to_string());
        if let Some(work) = &job.work
            && let Some(state) = &work.state
        {
            let failed = |e: std::io::Error| not_run(&format!("cannot keep its state: {e}"));
            place::state(&state.kept).map_err(failed)?;
            place::mount_point(&work.dir, &state.at).map_err(failed)?;
        }
        let state = job.work.as_ref().and_then(|work| work.state.as_ref());
        let state = state.map(|State { at, kept }| (at.as_str(), kept.as_path()));
        let work = job.work.as_ref().map(|work| sandbox::Work {
            dir: &work.dir,
            state,
        });
        let errand = Errand::new(&self.tools, &job.program, &job.tools, work.as_ref());
        let errand = errand.map_err(|e| not_run(&e))?;
        let mut command = errand.command(&job.args);
        for (var, secret) in &job.env {
            command.env(var.as_str(), OsStr::from_bytes(secret.bytes()));
        }
        let ran = program::run(&mut command, job.limit);
        drop(command);
        let ran = match ran {
            Ok(ran) => ran,
            Err(CallError::TimedOut { .. }) => return Err(ErrandError::TimedOut),
            Err(e) => return Err(not_run(&e)),
        };
        let exit = ran.status.code();
        let exit = exit.or_else(|| ran.status.signal().map(|signal| 128 + signal));
        let beyond = &ran.beyond;
        finish(
            exit.unwrap_or(128),
            ran.output,
            ran.truncated,
            beyond,
            &job.env,
        )
    }
}

/// What a [`MemoryErrands`] was asked: the job.
pub type Asked = Job;

/// What a [`MemoryErrands`] lets the next command do: print this and exit so, or fail.
pub type Scripted = Result<(i32, Vec<u8>), ErrandError>;

/// Errands that do what they are told to, for tests. What a command prints is held back
/// and cut as a real one's is.
#[derive(Default)]
pub struct MemoryErrands {
    script: Mutex<VecDeque<Scripted>>,
    asked: Mutex<Vec<Asked>>,
}

impl MemoryErrands {
    /// The next command does this. One with nothing scripted does not run.
    pub fn then(self, outcome: Scripted) -> Self {
        self.script
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(outcome);
        self
    }

    /// What it was asked, in order, since it was last asked this.
    pub fn asked(&self) -> Vec<Asked> {
        std::mem::take(&mut *self.asked.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Errands for MemoryErrands {
    fn run(&self, job: Job) -> Result<Ran, ErrandError> {
        check(&job)?;
        let next = self
            .script
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front();
        let next = next.unwrap_or_else(|| Err(ErrandError::NotRun("nothing scripted".into())));
        let ran = next.and_then(|(exit, output)| {
            let output = Zeroizing::new(output);
            let kept = Zeroizing::new(output[..output.len().min(CAP)].to_vec());
            let beyond = output.get(CAP..).unwrap_or_default();
            let beyond = &beyond[..beyond.len().min(MARGIN)];
            finish(exit, kept, output.len() > CAP, beyond, &job.env)
        });
        self.asked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(job);
        ran
    }
}

#[cfg(test)]
mod tests;
