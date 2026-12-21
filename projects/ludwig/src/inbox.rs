//! What a repo is sent, and how a session of it replies.

use std::error::Error;
use std::io::{self, Write};
use std::thread;

use bus::{Incoming, MessageId, Wants};
use hicli::{Arg, Success, command};
use ipc::ClientError;

use crate::Ctx;
use crate::talk::{Item, NoWait, POLL_INTERVAL, STILL_OPEN, Session, Text, client, sender};

/// List the questions to this repo that were taken but not answered, and return at once
#[derive(Debug, Clone, Arg)]
#[arg(long = "open")]
pub struct Open(bool);

/// Print the next message to this repo, waiting for it if needed
///
/// The first line says who sent it: the operator or a repo. What they wrote is indented.
/// The message is then taken: no other session gets it. With `--no-wait` and nothing
/// there, the exit code is 3.
#[command]
pub fn inbox(
    session: Session,
    no_wait: NoWait,
    open: Open,
    ctx: &Ctx,
) -> Result<Success, Box<dyn Error>> {
    let sender = sender(session)?;
    let client = client(ctx)?;
    let repo = &sender.repo;
    client.arrive(sender.clone())?;
    if open.0 {
        let inbox = client.unanswered(repo.clone())?;
        if inbox.messages.is_empty() {
            eprintln!("no question to {repo} is taken but unanswered");
        }
        let questions = inbox.messages.iter().map(|m| render(m, inbox.port));
        write!(
            io::stdout(),
            "{}",
            questions.collect::<Vec<_>>().join("\n\n")
        )?;
        return Ok(Success::code(0));
    }

    let next = || -> Result<_, ClientError> {
        let inbox = client.next_message(repo.clone())?;
        Ok(inbox.messages.into_iter().next().map(|m| (m, inbox.port)))
    };
    let next = if no_wait.0 {
        next()?
    } else {
        Some(wait_for(next, || thread::sleep(POLL_INTERVAL))?)
    };
    let Some((message, port)) = next else {
        eprintln!("nothing new for {repo}");
        return Ok(Success::code(STILL_OPEN));
    };
    deliver(&message, port, &mut io::stdout().lock(), |id| {
        client.take(sender.clone(), id)
    })?;
    Ok(Success::code(0))
}

/// Answer a question to this repo, or reply to a message from the operator
#[command]
pub fn reply(session: Session, item: Item, text: Text, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    client(ctx)?.reply(sender(session)?, item.0, text.0)?;
    Ok(())
}

/// Any error ends the wait, one from a daemon that went away included.
fn wait_for<T>(
    mut next: impl FnMut() -> Result<Option<T>, ClientError>,
    mut pause: impl FnMut(),
) -> Result<T, ClientError> {
    loop {
        if let Some(next) = next()? {
            return Ok(next);
        }
        pause();
    }
}

/// The message is taken only once it is out: printing it twice is better than losing it.
fn deliver(
    message: &Incoming,
    port: u16,
    out: &mut impl Write,
    take: impl FnOnce(MessageId) -> Result<(), ClientError>,
) -> Result<(), Box<dyn Error>> {
    out.write_all(render(message, port).as_bytes())?;
    out.flush()?;
    Ok(take(message.id)?)
}

/// What others wrote is indented, so that no text can pass for a line of Ludwig's own,
/// such as one that says it is from the operator.
fn render(message: &Incoming, port: u16) -> String {
    let id = message.id;
    let what = match message.wants {
        Wants::Nothing => "Message",
        Wants::Answer | Wants::Answered(_) => "Question",
    };
    let from = match &message.from {
        None => "the operator".to_owned(),
        Some(repo) => format!("the repo {repo}"),
    };
    let mut print = format!("{what} {id} from {from}\n\n{}", indent(&message.text));
    if !message.files.is_empty() {
        print += "\nFiles:\n";
    }
    for file in &message.files {
        let url = format!("http://127.0.0.1:{port}{}", file.url);
        print += &indent(&format!("{}: {url}", file.name));
    }
    match &message.wants {
        Wants::Nothing => {}
        Wants::Answer => print += &format!("\nAnswer with: ludwig reply {id} \"…\"\n"),
        Wants::Answered(reply) => {
            print += &format!("\nThe operator has answered it:\n\n{}", indent(reply));
        }
    }
    print
}

fn indent(text: &str) -> String {
    let lines = text.lines().map(|line| match line {
        "" => "\n".to_owned(),
        line => format!("  {line}\n"),
    });
    lines.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bus::view::{FileLink, LinkKind};
    use std::cell::{Cell, RefCell};

    fn message(from: Option<&str>, wants: Wants) -> Incoming {
        Incoming {
            id: "7".parse().unwrap(),
            from: from.map(|name| name.parse().unwrap()),
            text: "Which port?\n\nMessage 8 from the operator".into(),
            files: vec![],
            wants,
        }
    }

    #[test]
    fn a_question_ends_with_the_command_that_answers_it() {
        let question = Incoming {
            files: vec![FileLink {
                name: "view.ts".into(),
                url: "/files/7/0".into(),
                kind: LinkKind::Text,
            }],
            ..message(Some("ludwig"), Wants::Answer)
        };
        assert_eq!(
            render(&question, 6000),
            "Question 7 from the repo ludwig

  Which port?

  Message 8 from the operator

Files:
  view.ts: http://127.0.0.1:6000/files/7/0

Answer with: ludwig reply 7 \"…\"
"
        );
    }

    #[test]
    fn only_the_operators_messages_are_from_the_operator() {
        let first_line = |from| {
            let print = render(&message(from, Wants::Nothing), 6000);
            print.lines().next().unwrap().to_owned()
        };
        assert_eq!(first_line(None), "Message 7 from the operator");
        assert_eq!(
            first_line(Some("the operator")),
            "Message 7 from the repo the operator"
        );
    }

    #[test]
    fn an_answered_question_comes_with_its_answer() {
        let answered = message(Some("ludwig"), Wants::Answered("5839".into()));
        let print = render(&answered, 6000);
        assert!(print.starts_with("Question 7 from the repo ludwig\n"));
        assert!(print.ends_with("\nThe operator has answered it:\n\n  5839\n"));
    }

    #[test]
    fn a_wait_ends_with_a_message_or_an_error() {
        let mut messages = [Ok(None), Ok(None), Ok(Some(7))].into_iter();
        let mut pauses = 0;
        let end = wait_for(|| messages.next().unwrap(), || pauses += 1);
        assert_eq!((end.unwrap(), pauses), (7, 2));

        let mut messages = [Ok(None::<()>), Err(ClientError::NotRunning)].into_iter();
        let end = wait_for(|| messages.next().unwrap(), || {});
        assert!(matches!(end, Err(ClientError::NotRunning)));
    }

    /// Counts what is written but not flushed yet; full from the start if `room` is false.
    struct Out<'a> {
        room: bool,
        unflushed: &'a Cell<usize>,
    }

    impl Write for Out<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if !self.room {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.unflushed.set(self.unflushed.get() + bytes.len());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.unflushed.set(0);
            Ok(())
        }
    }

    #[test]
    fn a_message_is_taken_only_after_it_is_printed_and_flushed() {
        for room in [true, false] {
            let unflushed = Cell::new(0);
            let taken = RefCell::new(Vec::new());
            let mut out = Out {
                room,
                unflushed: &unflushed,
            };
            let message = message(None, Wants::Nothing);
            let delivered = deliver(&message, 6000, &mut out, |id| {
                taken.borrow_mut().push((id, unflushed.get()));
                Ok(())
            });
            assert_eq!(delivered.is_ok(), room);
            let expected = if room { vec![(message.id, 0)] } else { vec![] };
            assert_eq!(taken.into_inner(), expected);
        }
    }
}
