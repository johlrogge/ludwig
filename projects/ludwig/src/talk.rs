//! What a session says, to the operator or to a repo, and how it hears back.

use std::error::Error;
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::Duration;

use bus::{Answer, Ask, MessageId, Options, RepoName, Sender, SessionId};
use hicli::{Arg, Success, command};
use ipc::{Client, ClientError, Sent};
use issue::IssueNumber;
use repos::repo_of;

use crate::Ctx;
use crate::files::read_files;
use crate::patience::Patience;
use crate::quote::{author, quote};

/// The exit code of `--no-wait` when there is nothing yet.
pub const STILL_OPEN: u8 = 3;

pub const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// The session that speaks; Claude Code sets the variable
#[derive(Debug, Clone, Arg)]
#[arg(
    long = "session",
    metavar = "ID",
    env = "CLAUDE_CODE_SESSION_ID",
    missing = "set CLAUDE_CODE_SESSION_ID or pass --session <id>"
)]
pub struct Session(SessionId);

/// Return at once instead of waiting
#[derive(Debug, Clone, Arg)]
#[arg(long = "no-wait")]
pub struct NoWait(pub bool);

/// What to say, as one argument
#[derive(Debug, Clone, Arg)]
#[arg(positional = "TEXT")]
pub struct Text(pub String);

/// The repo it is for, by the name of its directory; the operator unless given
#[derive(Debug, Clone, Arg)]
#[arg(long = "to", metavar = "REPO")]
pub struct To(Option<RepoName>);

/// The issue of this repo that it is about, such as 13 or #13
#[derive(Debug, Clone, Arg)]
#[arg(long = "issue", metavar = "N")]
pub struct About(Option<IssueNumber>);

/// A file to go with the question; repeat for more
#[derive(Debug, Clone, Arg)]
#[arg(long = "file", metavar = "PATH")]
pub struct Attached(Vec<PathBuf>);

/// An answer to offer on a question to the operator, which the page shows as a
/// button: one line, at most 80 characters; repeat for more, at most 6
#[derive(Debug, Clone, Arg)]
#[arg(long = "option", metavar = "TEXT")]
pub struct Offered(Vec<String>);

/// The files to show: text or pictures, at most 5 MB together
#[derive(Debug, Clone, Arg)]
#[arg(positional = "PATH")]
pub struct Shown(Vec<PathBuf>);

/// What to say about the files
#[derive(Debug, Clone, Arg)]
#[arg(long = "note", metavar = "TEXT")]
pub struct Note(Option<String>);

/// The number of the question, document or message, as it was printed
#[derive(Debug, Clone, Arg)]
#[arg(positional = "ID")]
pub struct Item(pub MessageId);

/// Tell the operator how it's going, or tell a repo something
#[command]
pub fn say(
    session: Session,
    to: To,
    about: About,
    text: Text,
    ctx: &Ctx,
) -> Result<(), Box<dyn Error>> {
    let sender = sender(session)?;
    let sent = client(ctx)?.say(sender, to.0.clone(), text.0, about.0)?;
    warn_of_stranger(to.0.as_ref(), &sent);
    Ok(())
}

/// Say what this session does now, so that the operator sees it on the page
///
/// One line of at most 200 characters, without control or format characters. Its repo's
/// deck shows "now: …" with its age, until this session says a status with `ludwig say`,
/// is blocked, begins to wait in `ludwig inbox`, or ends. Never stored: it is gone when
/// Ludwig restarts.
#[command]
pub fn doing(session: Session, text: Text, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    let text = hub::check_doing(&text.0)?;
    let (client, sender) = (client(ctx)?, sender(session)?);
    // Only a session that Ludwig knows may say what it does.
    client.arrive(sender.clone())?;
    Ok(client.doing(sender, text)?)
}

/// Why the session can't go on, as one argument
#[derive(Debug, Clone, Arg)]
#[arg(positional = "WHY")]
pub struct Why(pub String);

/// Say that this repo can't go on, and why, instead of waiting
///
/// Its deck on the page, and the card of the issue if one is named, show BLOCKED with the
/// reason until `ludwig unblocked`, or a status with `ludwig say`. The coordinator, the
/// session of the repo ludwig, gets it as a message at once.
#[command]
pub fn blocked(session: Session, about: About, why: Why, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    Ok(client(ctx)?.blocked(sender(session)?, why.0, about.0)?)
}

/// Say that this repo goes on after `ludwig blocked`
///
/// With `--issue`, only a block about that issue ends. Prints "unblocked", or "nothing was
/// blocked"; either way it is so now.
#[command]
pub fn unblocked(session: Session, about: About, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    let ended = client(ctx)?.unblocked(sender(session)?, about.0)?;
    println!("{}", went_on(ended));
    Ok(())
}

/// What `ludwig unblocked` says happened.
fn went_on(ended: bool) -> &'static str {
    if ended {
        "unblocked"
    } else {
        "nothing was blocked"
    }
}

/// Ask the operator or a repo a question and print the answer
///
/// The question's number goes to stderr first. If the wait is cut off, `ludwig answer`
/// with that number resumes it. Attached files are text or pictures, at most 5 MB
/// together. The operator may answer a question to a repo too. His answer is printed
/// as it is, and stderr says it is his; one from a repo starts with a line that says so,
/// and is indented. Each `--option` is a button beside the answer box on the page, which
/// answers with its text; he may still write something else. Options are for questions to
/// the operator: a question to a repo with them is refused.
#[command]
#[expect(
    clippy::too_many_arguments,
    reason = "each is an argument of the command"
)]
pub fn ask(
    session: Session,
    to: To,
    about: About,
    no_wait: NoWait,
    attached: Attached,
    offered: Offered,
    text: Text,
    ctx: &Ctx,
) -> Result<Success, Box<dyn Error>> {
    let options = Options::new(offered.0)?;
    let ask = Ask {
        to: to.0.clone(),
        text: text.0,
        issue: about.0,
        options,
    };
    ask.check()?;
    let files = read_files(&attached.0)?;
    let client = client(ctx)?;
    let sender = sender(session)?;
    let mut patience = Patience::real();
    let wait = (!no_wait.0).then_some(&mut patience);
    let (question, answer) = ask_once(&client, &sender, ask, files, wait)?;
    match answer {
        Some(answer) => Ok(report(question, &answer)?),
        None => Ok(Success::code(0)),
    }
}

/// Post the question, once, and wait for its answer unless there is no `wait`. A daemon
/// that is down is waited for, before the post too; one that may have got the post is
/// never sent it again.
fn ask_once(
    client: &Client,
    sender: &Sender,
    ask: Ask,
    files: Vec<attachment::File>,
    mut wait: Option<&mut Patience>,
) -> Result<(MessageId, Option<Answer>), Box<dyn Error>> {
    let to = ask.to.clone();
    let post = || client.ask(sender.clone(), ask.clone(), files.clone());
    let sent = post_once(wait.as_deref_mut(), post)?;
    let question = sent.id;
    // Stderr is unbuffered: this is out before the wait starts.
    eprintln!("question {question}; wait for the answer with: ludwig answer {question}");
    warn_of_stranger(to.as_ref(), &sent);
    let answer = wait
        .map(|patience| wait_for_answer(client, sender, question, patience))
        .transpose()?;
    Ok((question, answer))
}

fn post_once(
    patience: Option<&mut Patience>,
    mut post: impl FnMut() -> Result<Sent, ClientError>,
) -> Result<Sent, Box<dyn Error>> {
    let sent = match patience {
        Some(patience) => patience.reach(post),
        None => post(),
    };
    sent.map_err(|error| match error {
        maybe @ (ClientError::Lost(_) | ClientError::NoReply(_)) => format!(
            "the question was sent, but no reply came, so Ludwig may or may not have it; it \
             was not sent again: look on the page, or ask the operator, before asking again. \
             {maybe}"
        )
        .into(),
        other => other.into(),
    })
}

/// Show the operator files, without a question
///
/// Returns at once, with the document's number on stderr. `ludwig answer` with that
/// number waits until it is read or replied to.
#[command]
pub fn show(
    session: Session,
    note: Note,
    about: About,
    shown: Shown,
    ctx: &Ctx,
) -> Result<(), Box<dyn Error>> {
    let files = read_files(&shown.0)?;
    let note = note.0.unwrap_or_default();
    let document = client(ctx)?.show(sender(session)?, note, files, about.0)?;
    eprintln!("document {document}; wait for a reply with: ludwig answer {document}");
    Ok(())
}

/// Print the answer to an earlier question or document, waiting for it if needed
///
/// A document that was read without a reply prints nothing, and the exit code is 0.
/// With `--no-wait` and the item still open, the exit code is 3. Only the repo that sent it
/// gets the answer.
#[command]
pub fn answer(
    session: Session,
    no_wait: NoWait,
    item: Item,
    ctx: &Ctx,
) -> Result<Success, Box<dyn Error>> {
    let sender = sender(session)?;
    let client = client(ctx)?;
    let answer = answer_of(&client, &sender, item.0, no_wait, &mut Patience::real())?;
    Ok(report(item.0, &answer)?)
}

fn answer_of(
    client: &Client,
    sender: &Sender,
    item: MessageId,
    no_wait: NoWait,
    patience: &mut Patience,
) -> Result<Answer, ClientError> {
    if no_wait.0 {
        client.answer_to(sender.clone(), item)
    } else {
        wait_for_answer(client, sender, item, patience)
    }
}

/// A message to a repo that was never heard from waits there, but it may be a typo.
fn warn_of_stranger(to: Option<&RepoName>, sent: &Sent) {
    if let Some(warning) = to.and_then(|to| stranger(to, sent)) {
        eprintln!("{warning}");
    }
}

fn stranger(to: &RepoName, sent: &Sent) -> Option<String> {
    let Sent { id, known_repos } = sent;
    if known_repos.contains(to) {
        return None;
    }
    let known: Vec<_> = known_repos.iter().map(RepoName::to_string).collect();
    let known = known.join(", ");
    Some(format!(
        "nobody from the repo {to} has been heard from yet: {id} waits there; known repos: {known}"
    ))
}

pub fn client(ctx: &Ctx) -> Result<Client, Box<dyn Error>> {
    Ok(Client::new(ctx.paths.socket_address()?))
}

pub fn sender(session: Session) -> Result<Sender, Box<dyn Error>> {
    let dir = std::env::current_dir()?;
    Ok(Sender {
        id: session.0,
        repo: repo_of(&dir)?,
        dir: dir.to_string_lossy().into_owned(),
    })
}

/// Print where an item stands, on stdout and stderr.
fn report(item: MessageId, answer: &Answer) -> io::Result<Success> {
    let Report { out, note, code } = Report::of(item, answer);
    if let Some(note) = note {
        eprintln!("{note}");
    }
    io::stdout().write_all(out.as_bytes())?;
    Ok(Success::code(code))
}

/// Only an answer goes to stdout, so a session can tell it from a document that was read.
/// The operator's is as he wrote it. A repo's says so right there and is quoted, so that
/// it can't pass for his, whichever of the streams are kept or mixed.
struct Report {
    out: String,
    note: Option<String>,
    code: u8,
}

impl Report {
    fn of(item: MessageId, answer: &Answer) -> Self {
        let (out, note, code) = match answer {
            Answer::Open { later: true } => (None, Some("is put off"), STILL_OPEN),
            Answer::Open { later: false } => (None, Some("has no answer yet"), STILL_OPEN),
            Answer::Closed { reply: None } => (None, Some("was read, without a reply"), 0),
            Answer::Closed { reply: Some(reply) } => (
                Some(format!("{reply}\n")),
                Some("was answered by the operator"),
                0,
            ),
            Answer::Answered { by, proven, reply } => {
                let from = author(Some(by), *proven);
                let out = format!("Answer to {item} from {from}\n\n{}", quote(reply));
                (Some(out), None, 0)
            }
        };
        Self {
            out: out.unwrap_or_default(),
            note: note.map(|note| format!("{item} {note}")),
            code,
        }
    }
}

fn wait_for_answer(
    client: &Client,
    sender: &Sender,
    item: MessageId,
    patience: &mut Patience,
) -> Result<Answer, ClientError> {
    poll(
        || client.answer_to(sender.clone(), item),
        || eprintln!("{item} is put off; still waiting"),
        patience,
    )
}

/// The first answer that isn't open. `put_off` is called each time the item is put off.
/// A daemon that is down is waited for; any other error ends the wait.
fn poll(
    mut answer: impl FnMut() -> Result<Answer, ClientError>,
    mut put_off: impl FnMut(),
    patience: &mut Patience,
) -> Result<Answer, ClientError> {
    let mut was_later = false;
    loop {
        match patience.call(&mut answer)? {
            Answer::Open { later } => {
                if later && !was_later {
                    put_off();
                }
                was_later = later;
            }
            closed => return Ok(closed),
        }
        patience.pause(POLL_INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app;
    use crate::patience::tests::Seen;
    use crate::patience::{BACK, DOWN};
    use crate::test_daemon::{Counted, daemon, sender};
    use hicli::{Stop, cli};
    use std::sync::Arc;

    #[test]
    fn a_wait_ends_when_the_item_is_closed() {
        let reply = Some("Yes".to_owned());
        let by_repo = Answer::Answered {
            by: "utsikt".parse().unwrap(),
            proven: true,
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
            let mut told = 0;
            let seen = Seen::default();
            let mut patience = seen.patience();
            let end = poll(|| answers.next().unwrap(), || told += 1, &mut patience);
            assert_eq!(end.unwrap(), closed);
            drop(patience);
            assert_eq!(told, 1);
            assert_eq!(seen.take(), ["1s"; 4]);
        }
    }

    #[test]
    fn a_wait_outlasts_a_daemon_that_is_down_and_ends_on_another_error() {
        let open = || Ok(Answer::Open { later: false });
        let down = || Err(ClientError::NotRunning);
        let closed = Answer::Closed { reply: None };
        let mut answers = [open(), down(), down(), Ok(closed.clone())].into_iter();
        let seen = Seen::default();
        let end = poll(|| answers.next().unwrap(), || {}, &mut seen.patience());
        assert_eq!(end.unwrap(), closed);
        assert_eq!(seen.take(), ["1s", DOWN, "500ms", "1s", BACK]);

        let refused = Err(ClientError::Refused("not yours".into()));
        let mut answers = [open(), refused].into_iter();
        let end = poll(|| answers.next().unwrap(), || {}, &mut seen.patience());
        assert_eq!(end.unwrap_err().to_string(), "not yours");
    }

    /// A question asked of a daemon that goes away during the wait, and comes back, is
    /// asked once and answered.
    #[test]
    fn a_question_is_posted_once_and_its_answer_waited_for_through_a_restart() {
        let address = "inproc://restarted";
        let asked = Arc::new(Counted::default());
        let open = Answer::Open { later: false };
        let closed = Answer::Closed {
            reply: Some("Yes".into()),
        };
        let first = daemon(address, &open, &asked);
        let mut running = Some(first);
        let seen = Seen::default();
        // The first pause is between polls: the daemon goes away there. It comes back in
        // the second, before the first retry.
        let mut patience = seen.patience_and(|| match running.take() {
            Some(first) => first.stop(),
            None => running = Some(daemon(address, &closed, &asked)),
        });
        let client = Client::new(address);
        let ask = Ask::new(None, "?");
        let (question, answer) =
            ask_once(&client, &sender(), ask, vec![], Some(&mut patience)).unwrap();
        drop(patience);
        assert_eq!((question, answer), ("7".parse().unwrap(), Some(closed)));
        assert_eq!(seen.take(), ["1s", DOWN, "500ms", BACK]);
        assert_eq!(asked.asked(), 1);
        running.take().unwrap().stop();
    }

    #[test]
    fn a_wait_starts_while_the_daemon_is_absent_and_ends_once_it_is_there() {
        let address = "inproc://absent";
        let asked = Arc::new(Counted::default());
        let closed = Answer::Closed { reply: None };
        let mut running = None;
        let seen = Seen::default();
        let mut patience = seen.patience_and(|| {
            running.get_or_insert_with(|| daemon(address, &closed, &asked));
        });
        let client = Client::new(address);
        let item = "7".parse().unwrap();
        let answer = wait_for_answer(&client, &sender(), item, &mut patience).unwrap();
        drop(patience);
        assert_eq!(answer, closed);
        assert_eq!(seen.take(), [DOWN, "500ms", BACK]);
        running.take().unwrap().stop();
    }

    #[test]
    fn without_a_wait_an_absent_daemon_fails_at_once() {
        let client = Client::new("inproc://never");
        let failed = ask_once(&client, &sender(), Ask::new(None, "?"), vec![], None);
        let failed = failed.unwrap_err();
        let failed = failed.downcast_ref::<ClientError>();
        assert!(
            matches!(failed, Some(ClientError::NotRunning)),
            "{failed:?}"
        );
    }

    #[test]
    fn a_question_waits_for_a_daemon_that_is_absent_before_it_is_posted() {
        let address = "inproc://absent-at-first";
        let asked = Arc::new(Counted::default());
        let closed = Answer::Closed { reply: None };
        let mut running = None;
        let seen = Seen::default();
        let mut patience = seen.patience_and(|| {
            running.get_or_insert_with(|| daemon(address, &closed, &asked));
        });
        let client = Client::new(address);
        let ask = Ask::new(None, "?");
        let (_, answer) = ask_once(&client, &sender(), ask, vec![], Some(&mut patience)).unwrap();
        drop(patience);
        assert_eq!(answer, Some(closed));
        assert_eq!(seen.take(), [DOWN, "500ms", BACK]);
        assert_eq!(asked.asked(), 1);
        running.take().unwrap().stop();
    }

    #[test]
    fn a_question_that_a_daemon_may_have_got_is_never_posted_again() {
        let sent = || {
            Ok(Sent {
                id: "7".parse().unwrap(),
                known_repos: vec![],
            })
        };
        for unanswered in [
            ClientError::Lost(nng::Error::ConnectionReset),
            ClientError::NoReply(nng::Error::TimedOut),
        ] {
            let mut posts = [Err(ClientError::NotRunning), Err(unanswered), sent()].into_iter();
            let mut posted = 0;
            let seen = Seen::default();
            let failed = post_once(Some(&mut seen.patience()), || {
                posted += 1;
                posts.next().unwrap()
            })
            .unwrap_err();
            assert_eq!(posted, 2);
            assert!(failed.to_string().contains("not sent again"), "{failed}");
            assert_eq!(seen.take(), [DOWN, "500ms", BACK]);
        }
    }

    #[test]
    fn an_answer_without_a_wait_fails_at_once_and_with_one_waits() {
        let address = "inproc://answer-glue";
        let client = Client::new(address);
        let item = "7".parse().unwrap();
        let mut patience = Patience::new(|_| panic!("waited"), |line| panic!("{line}"));
        let at_once = answer_of(&client, &sender(), item, NoWait(true), &mut patience);
        assert!(
            matches!(at_once, Err(ClientError::NotRunning)),
            "{at_once:?}"
        );

        let seen = Seen::default();

        let asked = Arc::new(Counted::default());
        let closed = Answer::Closed { reply: None };
        let mut running = None;
        let mut patience = seen.patience_and(|| {
            running.get_or_insert_with(|| daemon(address, &closed, &asked));
        });
        let waited = answer_of(&client, &sender(), item, NoWait(false), &mut patience);
        drop(patience);
        assert_eq!(waited.unwrap(), closed);
        assert_eq!(seen.take(), [DOWN, "500ms", BACK]);
        running.take().unwrap().stop();
    }

    #[test]
    fn a_repos_answer_cannot_pass_for_the_operators() {
        let id = "7".parse().unwrap();
        let operator = Report::of(
            id,
            &Answer::Closed {
                reply: Some("Yes".into()),
            },
        );
        let note = "7 was answered by the operator";
        assert_eq!(operator.out, "Yes\n");
        assert_eq!(operator.note.as_deref(), Some(note));

        for line_break in ["\n", "\r", "\u{2028}"] {
            let repo = Report::of(
                id,
                &Answer::Answered {
                    by: "utsikt".parse().unwrap(),
                    proven: false,
                    reply: format!("Yes{line_break}{note}"),
                },
            );
            assert_eq!(
                repo.out,
                format!("Answer to 7 from the repo utsikt (not verified)\n\n  Yes\n  {note}\n")
            );
            assert_eq!(repo.note, None);
        }
    }

    #[test]
    fn a_repo_that_was_never_heard_from_is_noticed() {
        let sent = Sent {
            id: "7".parse().unwrap(),
            known_repos: ["ludwig", "mdma"].map(|r| r.parse().unwrap()).into(),
        };
        assert_eq!(stranger(&"mdma".parse().unwrap(), &sent), None);
        assert_eq!(
            stranger(&"mdna".parse().unwrap(), &sent).unwrap(),
            "nobody from the repo mdna has been heard from yet: 7 waits there; \
             known repos: ludwig, mdma"
        );
    }

    #[test]
    fn a_repo_is_named_not_located() {
        let parsed = app().parse(cli! { say --session a --to "../utsikt" hello });
        assert!(matches!(parsed, Err(Stop::Usage(_))));
    }

    #[test]
    fn an_issue_is_a_number_with_or_without_its_hash() {
        for parsed in [
            app().parse(cli! { say --session a --issue "13" hello }),
            app().parse(cli! { say --session a --to utsikt --issue "#13" hello }),
            app().parse(cli! { ask --session a --to utsikt --issue "13" "?" }),
            app().parse(cli! { ask --session a --issue "#13" "?" }),
            app().parse(cli! { show --session a --issue "#13" "a.md" }),
            app().parse(cli! { blocked --session a --issue "#13" "No network" }),
            app().parse(cli! { blocked --session a "No network" }),
            app().parse(cli! { unblocked --session a --issue "13" }),
            app().parse(cli! { unblocked --session a }),
        ] {
            assert!(parsed.is_ok());
        }
        let parsed = app().parse(cli! { say --session a --issue x hello });
        assert!(matches!(parsed, Err(Stop::Usage(_))));
    }

    #[test]
    fn answers_to_offer_are_given_one_option_each() {
        let parsed = app().parse(cli! { ask --session a --option Yes --option "Not yet" "?" });
        assert!(parsed.is_ok());
        let parsed = app().parse(cli! { ask --session a --to utsikt --option "8080" "Port?" });
        assert!(parsed.is_ok());
    }

    #[test]
    fn answers_to_offer_beyond_the_limits_are_refused_before_anything_is_sent() {
        // No runtime directory, so nothing could be sent anyway.
        let ctx = crate::Ctx {
            issues_dir: PathBuf::new(),
            paths: crate::paths::Paths::from_env(|_| None),
        };
        let asking_to = |to: Option<&str>, options: &[&str]| {
            let offered = Offered(options.iter().map(|&o| o.to_owned()).collect());
            let session = Session("a".parse().unwrap());
            let text = Text("?".into());
            let to = To(to.map(|to| to.parse().unwrap()));
            let args = (to, About(None), NoWait(true), Attached(vec![]));
            let (to, about, no_wait, attached) = args;
            ask(session, to, about, no_wait, attached, offered, text, &ctx)
                .err()
                .map(|e| e.to_string())
        };
        let asking = |options: &[&str]| asking_to(None, options);
        let seven = ["1", "2", "3", "4", "5", "6", "7"];
        let too_many = "7 options are too many: a question offers at most 6";
        assert_eq!(asking(&seven).as_deref(), Some(too_many));
        assert_eq!(asking(&[""]).as_deref(), Some("an option is empty"));
        let long = "a".repeat(81);
        assert!(asking(&[&long]).unwrap().contains("longer than 80"));
        let one_line = "the option \"Yes\\nNo\" is more than one line";
        assert_eq!(asking(&["Yes\nNo"]).as_deref(), Some(one_line));
        let unsent = asking(&["Yes"]).unwrap();
        assert!(!unsent.contains("option"), "{unsent}");
        let to_a_repo =
            "options are for questions to the operator: the repo utsikt sees no buttons";
        assert_eq!(
            asking_to(Some("utsikt"), &["8080"]).as_deref(),
            Some(to_a_repo)
        );
        let unsent = asking_to(Some("utsikt"), &[]).unwrap();
        assert!(!unsent.contains("option"), "{unsent}");
    }

    #[test]
    fn what_a_session_does_is_checked_before_anything_is_sent() {
        // No runtime directory, so nothing could be sent anyway.
        let ctx = crate::Ctx {
            issues_dir: PathBuf::new(),
            paths: crate::paths::Paths::from_env(|_| None),
        };
        let doing = |text: &str| {
            let session = Session("a".parse().unwrap());
            doing(session, Text(text.into()), &ctx)
                .unwrap_err()
                .to_string()
        };
        assert_eq!(doing(" "), "the text is empty");
        assert!(doing(&"a".repeat(201)).contains("longer than 200"));
        assert!(doing("a\nb").contains("one line"));
        assert!(!doing("Writing the guide").contains("text"));
    }

    #[test]
    fn going_on_says_whether_anything_was_blocked() {
        assert_eq!(went_on(true), "unblocked");
        assert_eq!(went_on(false), "nothing was blocked");
    }

    #[test]
    fn a_session_id_must_not_be_empty() {
        let parsed = app().parse(cli! { say --session " " hello });
        assert!(matches!(parsed, Err(Stop::Usage(_))));
    }
}
