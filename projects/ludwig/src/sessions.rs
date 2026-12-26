//! The sessions that Ludwig runs: starting, joining and stopping them.

use std::error::Error;
use std::io::{self, BufRead, IsTerminal};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

use bus::RepoName;
use hicli::{Arg, command};
use ipc::{Client, ClientError, RunNow};
use runner::{Conversation, RunId, count};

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

/// Stop without asking
#[derive(Debug, Clone, Arg)]
#[arg(long = "yes")]
pub struct Yes(bool);

/// Start the session of a repo in the background
///
/// The repo must be on the list in ~/.config/ludwig/repos.json.
#[command]
pub fn start(resume: Resume, repo: Repo, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    let conversation = if resume.0 {
        Conversation::Latest
    } else {
        Conversation::New
    };
    let started = client(ctx)?.start(repo.0.clone(), conversation);
    started.map_err(|e| in_doubt(e, "the session may or may not have started"))?;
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
        return Err(format!("{} has no session to join; ludwig start starts one", repo.0).into());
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
///
/// Says first what that is, and asks. Returns when its last process is gone.
#[command]
pub fn stop(yes: Yes, repo: Repo, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    let client = client(ctx)?;
    let repo = repo.0;
    let run = running(&client, &repo)?;
    if !yes.0 && !confirmed()? {
        println!("{repo} goes on");
        return Ok(());
    }
    let stopped = client.stop(repo.clone(), run.clone());
    stopped.map_err(|e| in_doubt(e, "the session may or may not be stopping"))?;
    wait_until_gone(
        || client.run(repo.clone()),
        &run,
        || thread::sleep(STOP_POLL),
    )?;
    println!("{repo} is stopped");
    Ok(())
}

/// What a stop would end. Also says so.
fn running(client: &Client, repo: &RepoName) -> Result<RunId, Box<dyn Error>> {
    let now = client.run(repo.clone());
    match now.map_err(|e| in_doubt(e, "so nothing was stopped"))? {
        RunNow::Running {
            run,
            processes,
            memory,
        } => {
            let processes = count(&processes);
            println!("This ends {processes} of {repo} using {memory}, and any work in progress.");
            Ok(run)
        }
        RunNow::LeftBehind { processes } => Err(left_behind(processes).into()),
        RunNow::Nothing => Err(format!("nothing runs for {repo}").into()),
    }
}

fn confirmed() -> Result<bool, Box<dyn Error>> {
    let input = io::stdin();
    if !input.is_terminal() {
        return Err("nothing was stopped: without a terminal to ask in, it takes --yes".into());
    }
    eprint!("Stop it? [y/N] ");
    let mut answer = String::new();
    input.lock().read_line(&mut answer)?;
    Ok(is_yes(&answer))
}

fn is_yes(answer: &str) -> bool {
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

/// Wait until nothing is left of this run. A newer one is none of its business.
fn wait_until_gone(
    mut now: impl FnMut() -> Result<RunNow, ClientError>,
    run: &RunId,
    mut pause: impl FnMut(),
) -> Result<(), String> {
    loop {
        let unseen = |e| format!("the session was asked to stop, but can't be seen to end: {e}");
        match now().map_err(unseen)? {
            RunNow::Running { run: running, .. } if running == *run => pause(),
            RunNow::LeftBehind { processes } => return Err(left_behind(processes)),
            RunNow::Running { .. } | RunNow::Nothing => return Ok(()),
        }
    }
}

fn left_behind(processes: usize) -> String {
    format!(
        "the session was ended, but it left {} behind",
        count(&processes)
    )
}

/// An error that says what is known of the session. Without a reply that isn't much.
fn in_doubt(error: ClientError, session: &str) -> String {
    match error {
        ClientError::NotRunning
        | ClientError::Refused(_)
        | ClientError::OtherVersion(_)
        | ClientError::TooLarge
        | ClientError::GaveUp { .. } => error.to_string(),
        ClientError::Lost(cause) | ClientError::NoReply(cause) | ClientError::Transport(cause) => {
            format!(
                "no reply from the ludwig daemon ({cause}): {session}; the page shows what runs"
            )
        }
        ClientError::Unexpected(_) => format!("{error}: {session}"),
    }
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

    fn id(id: &str) -> RunId {
        RunId(id.into())
    }

    fn runs(run: &str) -> Result<RunNow, ClientError> {
        Ok(RunNow::Running {
            run: id(run),
            processes: 14,
            memory: "320 MB".into(),
        })
    }

    #[test]
    fn a_stop_waits_until_the_session_is_gone() {
        for end in [Ok(RunNow::Nothing), runs("run-2")] {
            let mut answers = [runs("run-1"), runs("run-1"), end].into_iter();
            let mut pauses = 0;
            let now = || answers.next().unwrap();
            wait_until_gone(now, &id("run-1"), || pauses += 1).unwrap();
            assert_eq!(pauses, 2);
        }
    }

    #[test]
    fn a_stop_never_says_more_than_is_known() {
        let mut left = [runs("run-1"), Ok(RunNow::LeftBehind { processes: 1 })].into_iter();
        let error = wait_until_gone(|| left.next().unwrap(), &id("run-1"), || {}).unwrap_err();
        assert_eq!(error, "the session was ended, but it left 1 process behind");
        let refused = || Err(ClientError::Refused("no systemd".into()));
        let error = wait_until_gone(refused, &id("run-1"), || {}).unwrap_err();
        assert!(
            error.ends_with("can't be seen to end: no systemd"),
            "{error}"
        );
    }

    #[test]
    fn only_a_yes_is_a_yes() {
        assert!(is_yes("y\n") && is_yes(" Yes\n"));
        assert!(!is_yes("\n") && !is_yes("") && !is_yes("no\n") && !is_yes("yikes"));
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
