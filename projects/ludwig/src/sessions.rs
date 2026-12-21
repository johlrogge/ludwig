//! The sessions that Ludwig runs: starting, joining and stopping them.

use std::error::Error;
use std::io;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

use bus::RepoName;
use hicli::{Arg, command};
use ipc::{ClientError, Stopping};
use runner::Conversation;

use crate::Ctx;
use crate::talk::client;

/// How often `stop` asks whether the session is gone.
const STOP_POLL: Duration = Duration::from_millis(200);

/// How long the hint stays before the session's screen covers it.
const HINT_TIME: Duration = Duration::from_millis(1500);

/// The repo's name, as it is on the page
#[derive(Debug, Clone, Arg)]
#[arg(positional = "REPO")]
pub struct Repo(RepoName);

/// Go on with the repo's latest conversation instead of a new one
#[derive(Debug, Clone, Arg)]
#[arg(long = "resume")]
pub struct Resume(bool);

/// Start the session of a repo in the background
///
/// The repo must be on the list in ~/.config/ludwig/repos.toml.
#[command]
pub fn start(resume: Resume, repo: Repo, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    let conversation = if resume.0 {
        Conversation::Latest
    } else {
        Conversation::New
    };
    client(ctx)?.start(repo.0.clone(), conversation)?;
    println!("{} is starting; ludwig join shows it", repo.0);
    Ok(())
}

/// Show a repo's session in this terminal; Ctrl+\ leaves it running
///
/// Works also while the daemon is down.
#[command]
pub fn join(repo: Repo, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    let instance = ctx.paths.instance()?;
    let terminal = instance.terminal(&repo.0);
    if !is_listening(&terminal)? {
        return Err(format!("nothing runs for {0}: ludwig start {0} starts it", repo.0).into());
    }
    println!("Ctrl+\\ leaves; the session goes on.");
    // dtach clears the screen.
    thread::sleep(HINT_TIME);
    let status = Command::new(instance.dtach())
        .arg("-a")
        .arg(&terminal)
        // The program in it draws its screen again.
        .args(["-r", "winch", "-z"])
        .status()
        .map_err(|e| format!("cannot run dtach: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("dtach failed: {status}").into())
    }
}

/// End a repo's session and everything it started
#[command]
pub fn stop(repo: Repo, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    let client = client(ctx)?;
    let stopping = client.stop(repo.0.clone())?;
    wait_until_gone(
        || client.runs(repo.0.clone(), stopping.run.clone()),
        || thread::sleep(STOP_POLL),
    )?;
    println!("{}", stopped(&repo.0, &stopping));
    Ok(())
}

fn wait_until_gone(
    mut runs: impl FnMut() -> Result<bool, ClientError>,
    mut pause: impl FnMut(),
) -> Result<(), ClientError> {
    while runs()? {
        pause();
    }
    Ok(())
}

fn stopped(repo: &RepoName, what: &Stopping) -> String {
    let Stopping {
        processes, memory, ..
    } = what;
    let processes = match processes {
        1 => "1 process".to_owned(),
        n => format!("{n} processes"),
    };
    format!("{repo} is stopped: {processes} ended, which used {memory}")
}

/// Whether a session holds the terminal. One that was killed leaves its socket behind.
fn is_listening(terminal: &Path) -> io::Result<bool> {
    use io::ErrorKind::{ConnectionRefused, NotFound};
    match UnixStream::connect(terminal) {
        Ok(_) => Ok(true),
        Err(e) if matches!(e.kind(), NotFound | ConnectionRefused) => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn a_stop_waits_until_the_session_is_gone() {
        let mut answers = [Ok(true), Ok(true), Ok(false)].into_iter();
        let mut pauses = 0;
        wait_until_gone(|| answers.next().unwrap(), || pauses += 1).unwrap();
        assert_eq!(pauses, 2);
        let lost = wait_until_gone(|| Err(ClientError::NotRunning), || {});
        assert!(matches!(lost, Err(ClientError::NotRunning)));
    }

    #[test]
    fn a_stop_says_what_it_ended() {
        let stopping = |processes| Stopping {
            run: runner::RunId("run-1".into()),
            processes,
            memory: "320 MB".into(),
        };
        let repo = "utsikt".parse().unwrap();
        assert_eq!(
            stopped(&repo, &stopping(14)),
            "utsikt is stopped: 14 processes ended, which used 320 MB"
        );
        assert!(stopped(&repo, &stopping(1)).contains("1 process ended"));
    }

    #[test]
    fn only_a_socket_that_someone_holds_can_be_joined() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("utsikt.sock");
        assert!(!is_listening(&socket).unwrap());
        let listener = UnixListener::bind(&socket).unwrap();
        assert!(is_listening(&socket).unwrap());
        drop(listener);
        assert!(!is_listening(&socket).unwrap());
    }
}
