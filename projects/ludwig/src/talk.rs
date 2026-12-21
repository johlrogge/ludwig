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
) -> Result<(), Box<dyn Error>> {
    let files = read_files(&attached.0)?;
    let client = client(ctx)?;
    let question = client.ask(sender(session)?, text.0, files)?;
    // Stderr is unbuffered: this is out before the wait starts.
    eprintln!("question {question}; wait for the answer with: ludwig answer {question}");
    if no_wait.0 {
        return Ok(());
    }
    print_reply(question, wait_for_reply(&client, question)?)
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
    let item = item.0;
    let reply = match client.answer_to(item)? {
        Answer::Closed { reply } => reply,
        Answer::Open { later } if no_wait.0 => {
            let state = if later {
                "is put off"
            } else {
                "has no answer yet"
            };
            eprintln!("{item} {state}");
            return Ok(Success::code(STILL_OPEN));
        }
        Answer::Open { .. } => wait_for_reply(&client, item)?,
    };
    print_reply(item, reply)?;
    Ok(Success::code(0))
}

fn client(ctx: &Ctx) -> Result<Client, Box<dyn Error>> {
    Ok(Client::new(ctx.paths.socket_address()?))
}

fn sender(session: Session) -> io::Result<Sender> {
    let dir = std::env::current_dir()?.to_string_lossy().into_owned();
    Ok(Sender { id: session.0, dir })
}

/// Only a reply goes to stdout, so a session can tell it from a document that was read.
fn print_reply(item: MessageId, reply: Option<String>) -> Result<(), Box<dyn Error>> {
    match reply {
        Some(reply) => writeln!(io::stdout(), "{reply}")?,
        None => eprintln!("{item} was read, without a reply"),
    }
    Ok(())
}

fn wait_for_reply(client: &Client, item: MessageId) -> Result<Option<String>, ClientError> {
    poll(
        || client.answer_to(item),
        || eprintln!("{item} is put off; still waiting"),
        || thread::sleep(POLL_INTERVAL),
    )
}

/// What the item is closed with. `put_off` is called each time it is put off. Any error
/// ends the wait, one from a daemon that went away included.
fn poll(
    mut answer: impl FnMut() -> Result<Answer, ClientError>,
    mut put_off: impl FnMut(),
    mut pause: impl FnMut(),
) -> Result<Option<String>, ClientError> {
    let mut was_later = false;
    loop {
        match answer()? {
            Answer::Closed { reply } => return Ok(reply),
            Answer::Open { later } => {
                if later && !was_later {
                    put_off();
                }
                was_later = later;
            }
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
        for reply in [Some("Yes".to_owned()), None] {
            let open = |later| Ok(Answer::Open { later });
            let closed = Ok(Answer::Closed {
                reply: reply.clone(),
            });
            let answers = [open(false), open(true), open(true), open(false), closed];
            let mut answers = answers.into_iter();
            let (mut told, mut pauses) = (0, 0);
            let end = poll(|| answers.next().unwrap(), || told += 1, || pauses += 1);
            assert_eq!(end.unwrap(), reply);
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
