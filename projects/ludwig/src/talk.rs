//! What a session says to the operator, and how it hears back.

use std::error::Error;
use std::io::{self, Write};
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use bus::{Answer, MessageId, Sender, SessionId};
use hicli::{Arg, Success, command};
use ipc::{Client, ClientError};

use crate::Ctx;
use crate::files::read_files;
use crate::repo::repo_of;

/// The exit code of `answer --no-wait` for an item that is still open.
const STILL_OPEN: u8 = 3;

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

/// What to tell the operator, as one argument
#[derive(Debug, Clone, Arg)]
#[arg(positional = "TEXT")]
pub struct Text(String);

/// A file to go with the question; repeat for more
#[derive(Debug, Clone, Arg)]
#[arg(long = "file", metavar = "PATH")]
pub struct Attached(Vec<PathBuf>);

/// The files to show: text or pictures, at most 5 MB together
#[derive(Debug, Clone, Arg)]
#[arg(positional = "PATH")]
pub struct Shown(Vec<PathBuf>);

/// What to say about the files
#[derive(Debug, Clone, Arg)]
#[arg(long = "note", metavar = "TEXT")]
pub struct Note(Option<String>);

/// The number of the question or document, as it was printed when it was sent
#[derive(Debug, Clone, Arg)]
#[arg(positional = "ID")]
pub struct Item(MessageId);

/// Tell the operator how it's going
#[command]
pub fn say(session: Session, text: Text, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    client(ctx)?.say(sender(session)?, text.0)?;
    Ok(())
}

/// Ask the operator a question and print the answer
///
/// The question's number goes to stderr first. If the wait is cut off, `ludwig answer`
/// with that number resumes it. Attached files are text or pictures, at most 5 MB
/// together.
#[command]
pub fn ask(
    session: Session,
    no_wait: NoWait,
    attached: Attached,
    text: Text,
    ctx: &Ctx,
) -> Result<Success, Box<dyn Error>> {
    let files = read_files(&attached.0)?;
    let client = client(ctx)?;
    let question = client.ask(sender(session)?, text.0, files)?;
    // Stderr is unbuffered: this is out before the wait starts.
    eprintln!("question {question}; wait for the answer with: ludwig answer {question}");
    if no_wait.0 {
        return Ok(Success::code(0));
    }
    Ok(report(question, wait_for_answer(&client, question)?)?)
}

/// Show the operator files, without a question
///
/// Returns at once, with the document's number on stderr. `ludwig answer` with that
/// number waits until it is read or replied to.
#[command]
pub fn show(session: Session, note: Note, shown: Shown, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    let files = read_files(&shown.0)?;
    let note = note.0.unwrap_or_default();
    let document = client(ctx)?.show(sender(session)?, note, files)?;
    eprintln!("document {document}; wait for a reply with: ludwig answer {document}");
    Ok(())
}

/// Print the answer to an earlier question or document, waiting for it if needed
///
/// A document that was read without a reply prints nothing, and the exit code is 0.
/// With `--no-wait` and the item still open, the exit code is 3.
#[command]
pub fn answer(no_wait: NoWait, item: Item, ctx: &Ctx) -> Result<Success, Box<dyn Error>> {
    let client = client(ctx)?;
    let answer = if no_wait.0 {
        client.answer_to(item.0)?
    } else {
        wait_for_answer(&client, item.0)?
    };
    Ok(report(item.0, answer)?)
}

fn client(ctx: &Ctx) -> Result<Client, Box<dyn Error>> {
    Ok(Client::new(ctx.paths.socket_address()?))
}

fn sender(session: Session) -> Result<Sender, Box<dyn Error>> {
    let dir = std::env::current_dir()?;
    Ok(Sender {
        id: session.0,
        repo: repo_of(&dir)?,
        dir: dir.to_string_lossy().into_owned(),
    })
}

/// Print where an item stands. Only a reply goes to stdout, so a session can tell it
/// from a document that was read. Stderr says so when it isn't the operator's.
fn report(item: MessageId, answer: Answer) -> io::Result<Success> {
    let reply = match answer {
        Answer::Open { later } => {
            let state = if later {
                "is put off"
            } else {
                "has no answer yet"
            };
            eprintln!("{item} {state}");
            return Ok(Success::code(STILL_OPEN));
        }
        Answer::Closed { reply: None } => {
            eprintln!("{item} was read, without a reply");
            return Ok(Success::code(0));
        }
        Answer::Closed { reply: Some(reply) } => reply,
        Answer::Answered { by, reply } => {
            eprintln!("{item} was answered by the repo {by}, not by the operator");
            reply
        }
    };
    writeln!(io::stdout(), "{reply}")?;
    Ok(Success::code(0))
}

fn wait_for_answer(client: &Client, item: MessageId) -> Result<Answer, ClientError> {
    poll(
        || client.answer_to(item),
        || eprintln!("{item} is put off; still waiting"),
        || thread::sleep(POLL_INTERVAL),
    )
}

/// The first answer that isn't open. `put_off` is called each time the item is put off.
/// Any error ends the wait, one from a daemon that went away included.
fn poll(
    mut answer: impl FnMut() -> Result<Answer, ClientError>,
    mut put_off: impl FnMut(),
    mut pause: impl FnMut(),
) -> Result<Answer, ClientError> {
    let mut was_later = false;
    loop {
        match answer()? {
            Answer::Open { later } => {
                if later && !was_later {
                    put_off();
                }
                was_later = later;
            }
            closed => return Ok(closed),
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
    fn a_wait_ends_when_the_item_is_closed() {
        let reply = Some("Yes".to_owned());
        let by_repo = Answer::Answered {
            by: "utsikt".parse().unwrap(),
            reply: "Yes".into(),
        };
        for closed in [
            Answer::Closed { reply },
            Answer::Closed { reply: None },
            by_repo,
        ] {
            let open = |later| Ok(Answer::Open { later });
            let end = Ok(closed.clone());
            let answers = [open(false), open(true), open(true), open(false), end];
            let mut answers = answers.into_iter();
            let (mut told, mut pauses) = (0, 0);
            let end = poll(|| answers.next().unwrap(), || told += 1, || pauses += 1);
            assert_eq!(end.unwrap(), closed);
            assert_eq!((told, pauses), (1, 4));
        }
    }

    #[test]
    fn a_wait_ends_when_the_daemon_is_gone() {
        let open = Ok(Answer::Open { later: false });
        let mut answers = [open, Err(ClientError::NotRunning)].into_iter();
        let error = poll(|| answers.next().unwrap(), || {}, || {}).unwrap_err();
        assert!(error.to_string().contains("isn't running"));
    }

    #[test]
    fn a_session_id_must_not_be_empty() {
        let parsed = app().parse(cli! { say --session " " hello });
        assert!(matches!(parsed, Err(Stop::Usage(_))));
    }
}
