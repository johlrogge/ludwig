//! One run of a listed command with one secret, outside the session's sandbox and without
//! the operator's powers: an errand. The command gets the secret in its environment, and
//! nowhere else; the session gets what it printed, unless that holds the secret.
//!
//! The secret is never in an argument, an error or a debug print. Ludwig wipes the copies it
//! makes when they are dropped; that is best effort: the standard library keeps one of its
//! own while it starts the command, and the command and the kernel have theirs.

mod withhold;

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use program::CallError;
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

/// Runs errands.
pub trait Errands: Send + Sync {
    /// Run `program` with `args`, and `secret` in the variable `var` of its environment,
    /// for at most `limit`.
    fn run(
        &self,
        program: &Path,
        args: &[String],
        var: &str,
        secret: Secret,
        limit: Duration,
    ) -> Result<Ran, ErrandError>;
}

/// Whether a variable and a secret can go in an environment at all. Which variables may
/// take a secret is the list's rule: [`repos::EnvName`].
fn check(var: &str, secret: &Secret) -> Result<(), ErrandError> {
    let refuse = |why: &str| Err(ErrandError::NotRun(why.to_owned()));
    if let Err(bad) = var.parse::<repos::EnvName>() {
        return refuse(&bad.to_string());
    }
    if secret.bytes().is_empty() {
        return refuse("the secret is empty");
    }
    if secret.bytes().contains(&0) {
        return refuse("the secret holds a NUL byte, which no environment can");
    }
    Ok(())
}

/// What the command printed, given only if it doesn't hold the secret. Either way it is
/// wiped from memory unless it is given.
/// What was cut, `beyond` holds the start of, so that a secret that the cut splits is
/// found whole.
fn finish(
    exit: i32,
    mut output: Zeroizing<Vec<u8>>,
    truncated: bool,
    beyond: &[u8],
    secret: &Secret,
) -> Result<Ran, ErrandError> {
    let holds = match truncated {
        false => Some(withhold::holds(&output, secret.bytes())),
        true => withhold::holds_cut(&output, beyond, MARGIN, secret.bytes()),
    };
    match holds {
        Some(true) => return Err(ErrandError::Withheld),
        None => return Err(ErrandError::Unchecked),
        Some(false) => {}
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
    fn run(
        &self,
        program: &Path,
        args: &[String],
        var: &str,
        secret: Secret,
        limit: Duration,
    ) -> Result<Ran, ErrandError> {
        check(var, &secret)?;
        let errand = Errand::new(&self.tools, program);
        let errand = errand.map_err(|e| ErrandError::NotRun(e.to_string()))?;
        let mut command = errand.command(args);
        command.env(var, OsStr::from_bytes(secret.bytes()));
        let ran = program::run(&mut command, limit);
        drop(command);
        let ran = match ran {
            Ok(ran) => ran,
            Err(CallError::TimedOut { .. }) => return Err(ErrandError::TimedOut),
            Err(e) => return Err(ErrandError::NotRun(e.to_string())),
        };
        let exit = ran.status.code();
        let exit = exit.or_else(|| ran.status.signal().map(|signal| 128 + signal));
        let beyond = &ran.beyond;
        finish(
            exit.unwrap_or(128),
            ran.output,
            ran.truncated,
            beyond,
            &secret,
        )
    }
}

/// What a [`MemoryErrands`] was asked.
#[derive(Debug)]
pub struct Asked {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub var: String,
    pub secret: Secret,
    pub limit: Duration,
}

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
    fn run(
        &self,
        program: &Path,
        args: &[String],
        var: &str,
        secret: Secret,
        limit: Duration,
    ) -> Result<Ran, ErrandError> {
        check(var, &secret)?;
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
            finish(exit, kept, output.len() > CAP, beyond, &secret)
        });
        self.asked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Asked {
                program: program.to_owned(),
                args: args.to_vec(),
                var: var.to_owned(),
                secret,
                limit,
            });
        ran
    }
}

#[cfg(test)]
mod tests;
