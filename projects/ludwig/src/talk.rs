//! What a session says to Joakim, and how it hears back.

use std::error::Error;
use std::io::{self, Write};
use std::thread;
use std::time::Duration;

use bus::{MessageId, Sender, SessionId};
use hicli::{Arg, Success, command};
use ipc::{Client, ClientError};

use crate::Ctx;

/// The exit code of `answer --no-wait` when there is no answer yet.
const NO_ANSWER_YET: u8 = 3;

const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// The session that speaks; Claude Code sets the variable
#[derive(Debug, Clone, Arg)]
#[arg(
    long = "session",
    metavar = "ID",
    env = "CLAUDE_CODE_SESSION_ID",
    missing = "set CLAUDE_CODE_SESSION_ID or pass --session <id>"
)]
pub struct Session(SessionId);

/// Return at once instead of waiting for the answer
#[derive(Debug, Clone, Arg)]
#[arg(long = "no-wait")]
pub struct NoWait(bool);

/// What to tell Joakim, as one argument
#[derive(Debug, Clone, Arg)]
#[arg(positional = "TEXT")]
pub struct Text(String);

/// The question's number, as `ask` printed it
#[derive(Debug, Clone, Arg)]
#[arg(positional = "ID")]
pub struct Question(MessageId);

/// Tell Joakim how it's going
#[command]
pub fn say(session: Session, text: Text, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    client(ctx)?.say(sender(session)?, text.0)?;
    Ok(())
}

/// Ask Joakim a question and print his answer
///
/// The question's number goes to stderr first. If the wait is cut off, `ludwig answer`
/// with that number resumes it.
#[command]
pub fn ask(session: Session, no_wait: NoWait, text: Text, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    let client = client(ctx)?;
    let question = client.ask(sender(session)?, text.0)?;
    // Stderr is unbuffered: this is out before the wait starts.
    eprintln!("question {question}; wait for the answer with: ludwig answer {question}");
    if no_wait.0 {
        return Ok(());
    }
    print_answer(&wait_for_answer(&client, question)?)
}

/// Print Joakim's answer to an earlier question, waiting for it if needed
///
/// With `--no-wait` and no answer yet, the exit code is 3.
#[command]
pub fn answer(no_wait: NoWait, question: Question, ctx: &Ctx) -> Result<Success, Box<dyn Error>> {
    let client = client(ctx)?;
    let question = question.0;
    let answer = if no_wait.0 {
        client.answer_to(question)?
    } else {
        Some(wait_for_answer(&client, question)?)
    };
    let Some(answer) = answer else {
        eprintln!("question {question} has no answer yet");
        return Ok(Success::code(NO_ANSWER_YET));
    };
    print_answer(&answer)?;
    Ok(Success::code(0))
}

fn client(ctx: &Ctx) -> Result<Client, Box<dyn Error>> {
    Ok(Client::new(ctx.paths.socket_address()?))
}

fn sender(session: Session) -> io::Result<Sender> {
    let dir = std::env::current_dir()?.to_string_lossy().into_owned();
    Ok(Sender { id: session.0, dir })
}

fn print_answer(answer: &str) -> Result<(), Box<dyn Error>> {
    writeln!(io::stdout(), "{answer}")?;
    Ok(())
}

fn wait_for_answer(client: &Client, question: MessageId) -> Result<String, ClientError> {
    poll(
        || client.answer_to(question),
        || thread::sleep(POLL_INTERVAL),
    )
}

/// Any error ends the wait, one from a daemon that went away included.
fn poll(
    mut answer: impl FnMut() -> Result<Option<String>, ClientError>,
    mut pause: impl FnMut(),
) -> Result<String, ClientError> {
    loop {
        if let Some(answer) = answer()? {
            return Ok(answer);
        }
        pause();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app;
    use hicli::{Stop, cli};

    #[test]
    fn a_wait_ends_with_the_answer() {
        let mut replies = [Ok(None), Ok(None), Ok(Some("Yes".to_owned()))].into_iter();
        let mut pauses = 0;
        let answer = poll(|| replies.next().unwrap(), || pauses += 1);
        assert_eq!(answer.unwrap(), "Yes");
        assert_eq!(pauses, 2);
    }

    #[test]
    fn a_wait_ends_when_the_daemon_is_gone() {
        let mut replies = [Ok(None), Err(ClientError::NotRunning)].into_iter();
        let error = poll(|| replies.next().unwrap(), || {}).unwrap_err();
        assert!(error.to_string().contains("just serve"));
    }

    #[test]
    fn a_session_id_must_not_be_empty() {
        let parsed = app().parse(cli! { say --session " " hello });
        assert!(matches!(parsed, Err(Stop::Usage(_))));
    }
}
