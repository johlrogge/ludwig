//! What a session says, to the operator or to a repo, and how it hears back.

use std::error::Error;
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::Duration;

use bus::{
    Answer, Ask, GivenPart, KEY_BYTES, MessageId, OpenPart, Parts, RepoName, SendKey, Sender,
    SessionId, WaitsOn,
};
use hicli::bpaf::{Parser, construct, long};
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

/// What a question asks: its parts, each with the answers it offers, and the answers
/// offered before any part. An `--option` belongs to the `--part` before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    parts: Vec<PartArg>,
    loose: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PartArg {
    text: String,
    options: Vec<String>,
}

const OPTION_HELP: &str = "An answer to offer on a question to the operator, which the page \
    shows as a button: one line, at most 80 characters; repeat for more, at most 6. After a \
    --part it is that part's";

impl Arg for Asked {
    const OPTIONAL: bool = true;

    fn parser() -> impl Parser<Self> {
        let option = || long("option").help(OPTION_HELP).argument::<String>("TEXT");
        let text = long("part")
            .help(
                "A part of the question to the operator, with an answer box of its own: at \
                 most 1000 characters; repeat for more, at most 8",
            )
            .argument::<String>("TEXT");
        let options = option().many();
        let parts = construct!(PartArg { text, options }).adjacent().many();
        let loose = option().many();
        construct!(Asked { parts, loose })
    }
}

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
    let (client, sender) = (client(ctx)?, sender(session)?);
    let say = |key| client.say(sender.clone(), to.0.clone(), text.0.clone(), about.0, key);
    let sent = send_once(say)?;
    warn_of_stranger(to.0.as_ref(), &sent);
    Ok(())
}

/// What the session does, as one argument; it may be left out with --issue
#[derive(Debug, Clone, Arg)]
#[arg(positional = "TEXT")]
pub struct DoingText(pub Option<String>);

/// The local issue of this repo that it works on, such as 13 or #13
#[derive(Debug, Clone, Arg)]
#[arg(long = "issue", metavar = "N")]
pub struct OnIssue(pub Option<IssueNumber>);

/// The subagent that works on the --issue, by an id of its own, such as its name
#[derive(Debug, Clone, Arg)]
#[arg(long = "agent", metavar = "ID")]
pub struct Agent(pub Option<String>);

/// Say what this session does now, or which issue it works on, so that the operator sees
/// it on the page
///
/// TEXT is one line of at most 200 characters, without control or format characters. Its
/// repo's deck shows "now: …" with its age, until this session says a status with
/// `ludwig say`, is blocked, goes idle, or ends.
///
/// With `--issue N`, the deck shows "#N" and its title next to whether the repo works,
/// until this session names another issue, the issue is done in the repo's issues, or the
/// session ends; idle doesn't end it. With `--agent ID` it is the subagent ID that works on
/// it, next to the session and its other subagents. An issue that the repo's issues don't
/// have, or have done, is refused. Never stored: all of it is gone when Ludwig restarts.
#[command]
pub fn doing(
    session: Session,
    on: OnIssue,
    agent: Agent,
    text: DoingText,
    ctx: &Ctx,
) -> Result<(), Box<dyn Error>> {
    let text = text.0.as_deref().map(hub::check_doing).transpose()?;
    if let Some(agent) = &agent.0 {
        if on.0.is_none() {
            return Err("--agent names who works on the --issue, so it needs one".into());
        }
        hub::check_agent_id(agent)?;
    }
    // One request with --issue, so that a refused text leaves no issue named, nor the
    // other way round.
    match (on.0, text) {
        (Some(issue), text) => client(ctx)?.on_issue(sender(session)?, issue, agent.0, text)?,
        (None, Some(text)) => client(ctx)?.doing(sender(session)?, text)?,
        (None, None) => {
            return Err(
                "say what this session does, or which issue it works on with --issue".into(),
            );
        }
    }
    Ok(())
}

/// Why the session can't go on, as one argument
#[derive(Debug, Clone, Arg)]
#[arg(positional = "WHY")]
pub struct Why(pub String);

/// What the block waits on: `operator` for the operator's answer to a question or document
/// of this repo, or a repo by the name of its directory; something else unless given
#[derive(Debug, Clone, Arg)]
#[arg(long = "on", metavar = "WHO")]
pub struct On(Option<WaitsOn>);

/// Say that this repo can't go on, and why, instead of waiting
///
/// Its deck on the page, and the card of the issue if one is named, show BLOCKED with the
/// reason until `ludwig unblocked`, or a status with `ludwig say`. The coordinator, the
/// session of the repo ludwig, gets it as a message at once, saying what holds of `--on`:
/// whether this repo has an open question to the repo it waits on. With `--on operator` it
/// gets none while this repo has a question or document open to the operator, and the deck
/// lists those as what the block waits for; an answer doesn't end the block.
#[command]
pub fn blocked(
    session: Session,
    about: About,
    on: On,
    why: Why,
    ctx: &Ctx,
) -> Result<(), Box<dyn Error>> {
    let (client, sender) = (client(ctx)?, sender(session)?);
    let on = on.0.unwrap_or_default();
    Ok(send_once(|key| {
        client.blocked(sender.clone(), why.0.clone(), about.0, on.clone(), key)
    })?)
}

/// Say that this repo goes on after `ludwig blocked`
///
/// With `--issue`, only a block about that issue ends. Prints "unblocked", or "nothing was
/// blocked"; either way it is so now.
#[command]
pub fn unblocked(session: Session, about: About, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    let (client, sender) = (client(ctx)?, sender(session)?);
    let ended = send_once(|key| client.unblocked(sender.clone(), about.0, key))?;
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
///
/// With `--part`, the question to the operator has several parts, from 2 to 8, each with
/// its own box, and an `--option` is a button of the part before it. He may answer some
/// parts and the rest later: each line of the answer is `part N: …`, later lines of one
/// answer indented by two spaces, and a last line lists the parts still open and how to
/// wait for them with `ludwig answer`.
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
    asked: Asked,
    text: Text,
    ctx: &Ctx,
) -> Result<Success, Box<dyn Error>> {
    let parts = asked.parts.into_iter().map(|p| (p.text, p.options));
    let ask = Ask {
        to: to.0.clone(),
        text: text.0,
        issue: about.0,
        parts: Parts::new(asked.loose, parts.collect())?,
    };
    ask.check()?;
    let files = read_files(&attached.0)?;
    let client = client(ctx)?;
    let sender = sender(session)?;
    let mut patience = Patience::real();
    let wait = !no_wait.0;
    let (question, answer) = ask_once(&client, &sender, ask, files, &mut patience, wait)?;
    match answer {
        Some(answer) => Ok(report(question, &answer, 0)?),
        None => Ok(Success::code(0)),
    }
}

/// Post the question, once however often it is tried, and wait for its answer if asked
/// to. A daemon that is down is waited for, but only by one who waits, before the post.
fn ask_once(
    client: &Client,
    sender: &Sender,
    ask: Ask,
    files: Vec<attachment::File>,
    patience: &mut Patience,
    wait: bool,
) -> Result<(MessageId, Option<Answer>), Box<dyn Error>> {
    let to = ask.to.clone();
    let key = send_key();
    let post = || client.ask(sender.clone(), ask.clone(), files.clone(), key.clone());
    // One who waits for the answer waits for the daemon to post it, too.
    let sent = if wait {
        patience.call(post)
    } else {
        patience.send(post)
    }?;
    let question = sent.id;
    // Stderr is unbuffered: this is out before the wait starts.
    eprintln!("question {question}; wait for the answer with: ludwig answer {question}");
    warn_of_stranger(to.as_ref(), &sent);
    let answer = wait
        .then(|| wait_for_answer(client, sender, question, 0, patience))
        .transpose()?;
    Ok((question, answer))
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
    let (client, sender) = (client(ctx)?, sender(session)?);
    let show = |key| client.show(sender.clone(), note.clone(), files.clone(), about.0, key);
    let document = send_once(show)?;
    eprintln!("document {document}; wait for a reply with: ludwig answer {document}");
    Ok(())
}

/// Wait for the operator's next submit after this one, of a question in parts
#[derive(Debug, Clone, Arg)]
#[arg(long = "after", metavar = "N")]
pub struct After(Option<u32>);

/// Print the answer to an earlier question or document, waiting for it if needed
///
/// A document that was read without a reply prints nothing, and the exit code is 0.
/// With `--no-wait` and the item still open, the exit code is 3. Only the repo that sent it
/// gets the answer. Of a question in parts, it prints the parts answered so far, once the
/// operator submitted any; with `--after N`, once he submitted again after his submit N,
/// or answered every part. Without a submit N yet, it says so at once.
#[command]
pub fn answer(
    session: Session,
    no_wait: NoWait,
    after: After,
    item: Item,
    ctx: &Ctx,
) -> Result<Success, Box<dyn Error>> {
    let sender = sender(session)?;
    let client = client(ctx)?;
    let after = after.0.unwrap_or(0);
    let mut patience = Patience::real();
    if after > 0 {
        let now = patience.call(|| client.answer_to(sender.clone(), item.0))?;
        beyond(item.0, &now, after)?;
    }
    let answer = answer_of(&client, &sender, item.0, no_wait, after, &mut patience)?;
    Ok(report(item.0, &answer, after)?)
}

/// Refuses to wait after a submit that there hasn't been: it would wait for one more.
fn beyond(item: MessageId, answer: &Answer, after: u32) -> Result<(), String> {
    let submits = match answer {
        Answer::Open { .. } => 0,
        Answer::Parts { given, .. } => given.iter().map(|given| given.submit).max().unwrap_or(0),
        Answer::Closed { .. } | Answer::Answered { .. } => return Ok(()),
    };
    match submits {
        n if n >= after => Ok(()),
        0 => Err(format!(
            "{item} has no submit yet, so there is none after submit {after}: wait for the \
             first with: ludwig answer {item}"
        )),
        n => Err(format!(
            "{item} has had {n} submits, so there is none after submit {after}: wait for the \
             next with: ludwig answer {item} --after {n}"
        )),
    }
}

fn answer_of(
    client: &Client,
    sender: &Sender,
    item: MessageId,
    no_wait: NoWait,
    after: u32,
    patience: &mut Patience,
) -> Result<Answer, ClientError> {
    if no_wait.0 {
        client.answer_to(sender.clone(), item)
    } else {
        wait_for_answer(client, sender, item, after, patience)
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

/// A key for one send, which every try of it gives, so that it is recorded once.
pub fn send_key() -> SendKey {
    let mut bytes = [0; KEY_BYTES];
    // A send whose key isn't random could pass for another's.
    getrandom::fill(&mut bytes).expect("the operating system gives random bytes");
    SendKey::from_bytes(bytes)
}

/// Make a send with a new key. Once a try may have reached the daemon, make it again with
/// the same key, through the time that the daemon is down or stuck, until a daemon replies:
/// it records the send once. A daemon that isn't there for the first try isn't waited for.
pub fn send_once<T>(send: impl Fn(SendKey) -> Result<T, ClientError>) -> Result<T, ClientError> {
    tried_once(&mut Patience::real(), send_key(), send)
}

pub(crate) fn tried_once<T>(
    patience: &mut Patience,
    key: SendKey,
    send: impl Fn(SendKey) -> Result<T, ClientError>,
) -> Result<T, ClientError> {
    patience.send(|| send(key.clone()))
}

pub fn client(ctx: &Ctx) -> Result<Client, Box<dyn Error>> {
    Ok(Client::new(ctx.paths.socket_address()?))
}

pub fn sender(session: Session) -> Result<Sender, Box<dyn Error>> {
    sender_of(session.0)
}

/// The session, in the repo of the directory that it is in.
pub fn sender_of(id: SessionId) -> Result<Sender, Box<dyn Error>> {
    let dir = std::env::current_dir()?;
    Ok(Sender {
        id,
        repo: repo_of(&dir)?,
        dir: dir.to_string_lossy().into_owned(),
    })
}

/// Print where an item stands, on stdout and stderr.
fn report(item: MessageId, answer: &Answer, after: u32) -> io::Result<Success> {
    let Report { out, note, code } = Report::of(item, answer, after);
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
    fn of(item: MessageId, answer: &Answer, after: u32) -> Self {
        if !news(answer, after) {
            let note = Some(format!("{item} has no answer since submit {after}"));
            return Self {
                out: String::new(),
                note,
                code: STILL_OPEN,
            };
        }
        let (out, note, code) = match answer {
            Answer::Open { later: true } => (None, Some("is put off"), STILL_OPEN),
            Answer::Open { later: false } => (None, Some("has no answer yet"), STILL_OPEN),
            Answer::Closed { reply: None, .. } => (None, Some("was read, without a reply"), 0),
            Answer::Closed {
                reply: Some(reply),
                amended,
            } => (
                Some(format!("{reply}\n")),
                Some(if *amended {
                    "was answered by the operator (amended)"
                } else {
                    "was answered by the operator"
                }),
                0,
            ),
            Answer::Answered { by, proven, reply } => {
                let from = author(Some(by), *proven);
                let out = format!("Answer to {item} from {from}\n\n{}", quote(reply));
                (Some(out), None, 0)
            }
            Answer::Parts { given, open, .. } => {
                let note = if open.is_empty() {
                    "was answered by the operator"
                } else {
                    "was answered in part by the operator"
                };
                (Some(by_part(item, given, open)), Some(note), 0)
            }
        };
        Self {
            out: out.unwrap_or_default(),
            note: note.map(|note| format!("{item} {note}")),
            code,
        }
    }
}

/// The answers to a question in parts, one part a line, and the parts still open.
fn by_part(item: MessageId, given: &[GivenPart], open: &[OpenPart]) -> String {
    let mut out = String::new();
    for GivenPart {
        part,
        answer,
        amended,
        ..
    } in given
    {
        let answer = answer.replace("\r\n", "\n");
        let lines: Vec<_> = answer.split(bus::text::is_line_break).collect();
        let amended = if *amended { " (amended)" } else { "" };
        out += &format!("part {part}{amended}: {}\n", lines.join("\n  "));
    }
    if !open.is_empty() {
        let open: Vec<_> = open
            .iter()
            .map(|open| format!("part {}", open.part))
            .collect();
        let last = given.iter().map(|given| given.submit).max().unwrap_or(0);
        out += &format!(
            "still open: {}; wait for them with: ludwig answer {item} --after {last}\n",
            open.join(", ")
        );
    }
    out
}

/// Whether the answer is one to print: neither open nor, of a question in parts, only
/// what was submitted by the submit `after`, unless every part is answered.
fn news(answer: &Answer, after: u32) -> bool {
    match answer {
        Answer::Open { .. } => false,
        Answer::Parts { given, open, .. } => {
            open.is_empty() || given.iter().any(|given| given.submit > after)
        }
        Answer::Closed { .. } | Answer::Answered { .. } => true,
    }
}

/// Whether the operator put off what has no news.
fn put_off_now(answer: &Answer) -> bool {
    match answer {
        Answer::Open { later } | Answer::Parts { later, .. } => *later,
        Answer::Closed { .. } | Answer::Answered { .. } => false,
    }
}

fn wait_for_answer(
    client: &Client,
    sender: &Sender,
    item: MessageId,
    after: u32,
    patience: &mut Patience,
) -> Result<Answer, ClientError> {
    poll(
        || client.answer_to(sender.clone(), item),
        || eprintln!("{item} is put off; still waiting"),
        after,
        patience,
    )
}

/// The first answer with [news](news) since the submit `after`. `put_off` is called each
/// time the item is put off. A daemon that is down is waited for; any other error ends the
/// wait.
fn poll(
    mut answer: impl FnMut() -> Result<Answer, ClientError>,
    mut put_off: impl FnMut(),
    after: u32,
    patience: &mut Patience,
) -> Result<Answer, ClientError> {
    let mut was_later = false;
    loop {
        let answer = patience.call(&mut answer)?;
        if news(&answer, after) {
            return Ok(answer);
        }
        let later = put_off_now(&answer);
        if later && !was_later {
            put_off();
        }
        was_later = later;
        patience.pause(POLL_INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app;
    use crate::patience::tests::Seen;
    use crate::patience::{BACK, DOWN, STUCK};
    use crate::test_daemon::{Counted, daemon, sender};
    use hicli::{Stop, cli};
    use std::cell::RefCell;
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
            Answer::Closed {
                reply,
                amended: false,
            },
            Answer::Closed {
                reply: None,
                amended: false,
            },
            by_repo,
        ] {
            let open = |later| Ok(Answer::Open { later });
            let end = Ok(closed.clone());
            let answers = [open(false), open(true), open(true), open(false), end];
            let mut answers = answers.into_iter();
            let mut told = 0;
            let seen = Seen::default();
            let mut patience = seen.patience();
            let end = poll(|| answers.next().unwrap(), || told += 1, 0, &mut patience);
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
        let closed = Answer::Closed {
            reply: None,
            amended: false,
        };
        let mut answers = [open(), down(), down(), Ok(closed.clone())].into_iter();
        let seen = Seen::default();
        let end = poll(|| answers.next().unwrap(), || {}, 0, &mut seen.patience());
        assert_eq!(end.unwrap(), closed);
        assert_eq!(seen.take(), ["1s", DOWN, "500ms", "1s", BACK]);

        let refused = Err(ClientError::Refused("not yours".into()));
        let mut answers = [open(), refused].into_iter();
        let end = poll(|| answers.next().unwrap(), || {}, 0, &mut seen.patience());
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
            amended: false,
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
            ask_once(&client, &sender(), ask, vec![], &mut patience, true).unwrap();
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
        let closed = Answer::Closed {
            reply: None,
            amended: false,
        };
        let mut running = None;
        let seen = Seen::default();
        let mut patience = seen.patience_and(|| {
            running.get_or_insert_with(|| daemon(address, &closed, &asked));
        });
        let client = Client::new(address);
        let item = "7".parse().unwrap();
        let answer = wait_for_answer(&client, &sender(), item, 0, &mut patience).unwrap();
        drop(patience);
        assert_eq!(answer, closed);
        assert_eq!(seen.take(), [DOWN, "500ms", BACK]);
        running.take().unwrap().stop();
    }

    #[test]
    fn without_a_wait_an_absent_daemon_fails_at_once() {
        let client = Client::new("inproc://never");
        let mut patience = Patience::new(|_| panic!("waited"), |line| panic!("{line}"));
        let ask = Ask::new(None, "?");
        let failed = ask_once(&client, &sender(), ask, vec![], &mut patience, false);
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
        let closed = Answer::Closed {
            reply: None,
            amended: false,
        };
        let mut running = None;
        let seen = Seen::default();
        let mut patience = seen.patience_and(|| {
            running.get_or_insert_with(|| daemon(address, &closed, &asked));
        });
        let client = Client::new(address);
        let ask = Ask::new(None, "?");
        let (_, answer) = ask_once(&client, &sender(), ask, vec![], &mut patience, true).unwrap();
        drop(patience);
        assert_eq!(answer, Some(closed));
        assert_eq!(seen.take(), [DOWN, "500ms", BACK]);
        assert_eq!(asked.asked(), 1);
        running.take().unwrap().stop();
    }

    /// The daemon records a send with a key that it knows once: see the hub's tests.
    #[test]
    fn a_send_that_a_daemon_may_have_got_is_made_again_with_the_same_key() {
        let sent = || {
            Ok(Sent {
                id: "7".parse().unwrap(),
                known_repos: vec![],
            })
        };
        let lost = || Err(ClientError::Lost(nng::Error::ConnectionReset));
        let stuck = || Err(ClientError::NoReply(nng::Error::TimedOut));
        let posts =
            RefCell::new([lost(), Err(ClientError::NotRunning), stuck(), sent()].into_iter());
        let keys = RefCell::new(Vec::new());
        let seen = Seen::default();
        let key = SendKey::from_bytes([1; KEY_BYTES]);
        let got = tried_once(&mut seen.patience(), key.clone(), |key| {
            keys.borrow_mut().push(key);
            posts.borrow_mut().next().unwrap()
        });
        assert_eq!(got.unwrap().id, "7".parse().unwrap());
        assert_eq!(keys.take(), [key.clone(), key.clone(), key.clone(), key]);
        assert_eq!(seen.take(), [DOWN, "500ms", DOWN, "1s", STUCK, "2s", BACK]);
        assert_ne!(send_key(), send_key());
    }

    #[test]
    fn an_answer_without_a_wait_fails_at_once_and_with_one_waits() {
        let address = "inproc://answer-glue";
        let client = Client::new(address);
        let item = "7".parse().unwrap();
        let mut patience = Patience::new(|_| panic!("waited"), |line| panic!("{line}"));
        let at_once = answer_of(&client, &sender(), item, NoWait(true), 0, &mut patience);
        assert!(
            matches!(at_once, Err(ClientError::NotRunning)),
            "{at_once:?}"
        );

        let seen = Seen::default();

        let asked = Arc::new(Counted::default());
        let closed = Answer::Closed {
            reply: None,
            amended: false,
        };
        let mut running = None;
        let mut patience = seen.patience_and(|| {
            running.get_or_insert_with(|| daemon(address, &closed, &asked));
        });
        let waited = answer_of(&client, &sender(), item, NoWait(false), 0, &mut patience);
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
                amended: false,
            },
            0,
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
                0,
            );
            assert_eq!(
                repo.out,
                format!("Answer to 7 from the repo utsikt (not verified)\n\n  Yes\n  {note}\n")
            );
            assert_eq!(repo.note, None);
        }
    }

    fn in_parts(given: &[(u32, &str, u32)], open: &[u32]) -> Answer {
        let part = |n: u32| n.to_string().parse().unwrap();
        let given = given.iter().map(|&(n, answer, submit)| GivenPart {
            part: part(n),
            text: format!("Part {n}?"),
            answer: answer.into(),
            submit,
            amended: false,
        });
        let open = open.iter().map(|&n| OpenPart {
            part: part(n),
            text: format!("Part {n}?"),
        });
        Answer::Parts {
            given: given.collect(),
            open: open.collect(),
            later: false,
        }
    }

    #[test]
    fn answers_to_parts_are_printed_by_part_with_the_parts_still_open() {
        let id = "11".parse().unwrap();
        let some = in_parts(
            &[(2, "8080", 1), (3, "Yes\r\npart 1: no\rmore", 2)],
            &[1, 4],
        );
        let report = Report::of(id, &some, 0);
        assert_eq!(
            report.out,
            "part 2: 8080\npart 3: Yes\n  part 1: no\n  more\n\
             still open: part 1, part 4; wait for them with: ludwig answer 11 --after 2\n"
        );
        let note = "11 was answered in part by the operator";
        assert_eq!((report.note.as_deref(), report.code), (Some(note), 0));

        let all = in_parts(&[(1, "Me", 1), (2, "80", 1)], &[]);
        let report = Report::of(id, &all, 1);
        assert_eq!(report.out, "part 1: Me\npart 2: 80\n");
        let note = "11 was answered by the operator";
        assert_eq!((report.note.as_deref(), report.code), (Some(note), 0));

        let report = Report::of(id, &some, 2);
        assert_eq!((report.out.as_str(), report.code), ("", STILL_OPEN));
        let note = "11 has no answer since submit 2";
        assert_eq!(report.note.as_deref(), Some(note));
    }

    #[test]
    fn an_amended_answer_is_printed_as_it_is_now_and_says_so() {
        let id = "12".parse().unwrap();
        let one = Answer::Closed {
            reply: Some("No".into()),
            amended: true,
        };
        let report = Report::of(id, &one, 0);
        assert_eq!(report.out, "No\n");
        let note = "12 was answered by the operator (amended)";
        assert_eq!(report.note.as_deref(), Some(note));

        let Answer::Parts {
            mut given,
            open,
            later,
        } = in_parts(&[(1, "0.3.0", 2)], &[2])
        else {
            unreachable!()
        };
        given[0].amended = true;
        let parts = Answer::Parts { given, open, later };
        let report = Report::of(id, &parts, 0);
        assert_eq!(
            report.out,
            "part 1 (amended): 0.3.0\n\
             still open: part 2; wait for them with: ludwig answer 12 --after 2\n"
        );
        assert_eq!(
            Report::of(id, &parts, 2).out,
            "",
            "an amendment is no submit"
        );
    }

    #[test]
    fn a_wait_for_parts_ends_at_the_next_submit_or_when_every_part_is_answered() {
        let first = in_parts(&[(1, "Me", 1)], &[2, 3]);
        let second = in_parts(&[(1, "Me", 1), (2, "80", 2)], &[3]);
        let all = in_parts(&[(1, "Me", 1), (2, "80", 2), (3, "x", 3)], &[]);
        let open = Answer::Open { later: false };
        let answers = [open, first.clone(), first.clone(), second.clone()];
        let mut answers = answers.into_iter().map(Ok);
        let seen = Seen::default();
        let end = poll(|| answers.next().unwrap(), || {}, 0, &mut seen.patience());
        assert_eq!(end.unwrap(), first);
        let mut answers = [first.clone(), second.clone()].into_iter().map(Ok);
        let end = poll(|| answers.next().unwrap(), || {}, 1, &mut seen.patience());
        assert_eq!(end.unwrap(), second);
        let mut answers = [all.clone()].into_iter().map(Ok);
        let end = poll(|| answers.next().unwrap(), || {}, 3, &mut seen.patience());
        assert_eq!(end.unwrap(), all, "nothing is left to wait for");

        let Answer::Parts { given, open, .. } = first.clone() else {
            unreachable!()
        };
        let put_off = Answer::Parts {
            given,
            open,
            later: true,
        };
        let mut answers = [put_off.clone(), put_off, second.clone()]
            .into_iter()
            .map(Ok);
        let mut told = 0;
        let end = poll(
            || answers.next().unwrap(),
            || told += 1,
            1,
            &mut seen.patience(),
        );
        assert_eq!((end.unwrap(), told), (second, 1));
    }

    #[test]
    fn a_wait_after_a_submit_that_there_has_not_been_is_refused_plainly() {
        let id = "11".parse().unwrap();
        let open = Answer::Open { later: false };
        assert_eq!(
            beyond(id, &open, 1),
            Err(
                "11 has no submit yet, so there is none after submit 1: wait for the first \
                 with: ludwig answer 11"
                    .into()
            )
        );
        assert_eq!(beyond(id, &open, 0), Ok(()));
        let twice = in_parts(&[(1, "Me", 1), (2, "80", 2)], &[3]);
        assert_eq!(beyond(id, &twice, 2), Ok(()));
        assert_eq!(
            beyond(id, &twice, 3),
            Err(
                "11 has had 2 submits, so there is none after submit 3: wait for the next \
                 with: ludwig answer 11 --after 2"
                    .into()
            )
        );
        let closed = Answer::Closed {
            reply: None,
            amended: false,
        };
        assert_eq!(beyond(id, &closed, 5), Ok(()));
    }

    #[test]
    fn a_wait_after_a_submit_is_asked_for_by_number() {
        let parsed = app().parse(cli! { answer --session a --after 2 "11" });
        assert!(parsed.is_ok());
        let parsed = app().parse(cli! { answer --session a --after two "11" });
        assert!(matches!(parsed, Err(Stop::Usage(_))));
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
            app().parse(cli! { blocked --session a --on operator "Which board?" }),
            app().parse(cli! { blocked --session a --on utsikt --issue "13" "No h()" }),
            app().parse(cli! { unblocked --session a --issue "13" }),
            app().parse(cli! { unblocked --session a }),
        ] {
            assert!(parsed.is_ok());
        }
        let parsed = app().parse(cli! { say --session a --issue x hello });
        assert!(matches!(parsed, Err(Stop::Usage(_))));
        let parsed = app().parse(cli! { blocked --session a --on "a/b" "No h()" });
        assert!(matches!(parsed, Err(Stop::Usage(_))), "a repo's name");
    }

    #[test]
    fn an_option_belongs_to_the_part_before_it() {
        let parse = |args: &[&str]| Asked::parser().to_options().run_inner(args).unwrap();
        let part = |text: &str, options: &[&str]| PartArg {
            text: text.into(),
            options: options.iter().map(|&o| o.into()).collect(),
        };
        let asked = parse(&[
            "--part", "Who?", "--part", "Port?", "--option", "5839", "--option", "8080", "--part",
            "Name?", "--option", "x",
        ]);
        assert_eq!(
            asked,
            Asked {
                parts: vec![
                    part("Who?", &[]),
                    part("Port?", &["5839", "8080"]),
                    part("Name?", &["x"])
                ],
                loose: vec![],
            }
        );
        let asked = parse(&["--option", "Yes", "--option", "No"]);
        let loose = vec!["Yes".to_owned(), "No".to_owned()];
        assert_eq!(
            asked,
            Asked {
                parts: vec![],
                loose
            }
        );
        let asked = parse(&["--option", "Yes", "--part", "Who?", "--option", "Me"]);
        let loose = vec!["Yes".to_owned()];
        let parts = vec![part("Who?", &["Me"])];
        assert_eq!(asked, Asked { parts, loose });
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
            let offered = Asked {
                parts: vec![],
                loose: options.iter().map(|&o| o.to_owned()).collect(),
            };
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
    fn parts_beyond_the_limits_are_refused_before_anything_is_sent() {
        // No runtime directory, so nothing could be sent anyway.
        let ctx = crate::Ctx {
            issues_dir: PathBuf::new(),
            paths: crate::paths::Paths::from_env(|_| None),
        };
        let asking_to = |to: Option<&str>, parts: &[&str], loose: &[&str]| {
            let part = |text: &&str| PartArg {
                text: (*text).to_owned(),
                options: vec![],
            };
            let loose = loose.iter().map(|&o| o.to_owned()).collect();
            let asked = Asked {
                parts: parts.iter().map(part).collect(),
                loose,
            };
            let session = Session("a".parse().unwrap());
            let to = To(to.map(|to| to.parse().unwrap()));
            let text = Text("Vision".into());
            let (about, no_wait, attached) = (About(None), NoWait(true), Attached(vec![]));
            ask(session, to, about, no_wait, attached, asked, text, &ctx)
                .err()
                .map(|e| e.to_string())
                .unwrap()
        };
        let nine = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
        assert!(asking_to(None, &nine, &[]).contains("at most 8"));
        assert!(asking_to(None, &["Who?"], &[]).contains("at least 2"));
        let long = "a".repeat(1001);
        assert!(asking_to(None, &["Who?", &long], &[]).contains("longer than 1000"));
        let loose = asking_to(None, &["Who?", "Port?"], &["Yes"]);
        assert!(loose.contains("before the first part"), "{loose}");
        let to_a_repo = asking_to(Some("utsikt"), &["Who?", "Port?"], &[]);
        assert!(to_a_repo.contains("sees no answer boxes"), "{to_a_repo}");
        let unsent = asking_to(None, &["Who?", "Port?"], &[]);
        assert!(!unsent.contains("part"), "{unsent}");
    }

    #[test]
    fn what_a_session_does_is_checked_before_anything_is_sent() {
        // No runtime directory, so nothing could be sent anyway.
        let ctx = crate::Ctx {
            issues_dir: PathBuf::new(),
            paths: crate::paths::Paths::from_env(|_| None),
        };
        let saying = |text: Option<&str>, issue: Option<&str>, agent: Option<&str>| {
            let session = Session("a".parse().unwrap());
            let on = OnIssue(issue.map(|n| n.parse().unwrap()));
            let agent = Agent(agent.map(str::to_owned));
            let text = DoingText(text.map(str::to_owned));
            doing(session, on, agent, text, &ctx)
                .unwrap_err()
                .to_string()
        };
        let doing = |text: &str| saying(Some(text), None, None);
        assert_eq!(doing(" "), "the text is empty");
        assert!(doing(&"a".repeat(201)).contains("longer than 200"));
        assert!(doing("a\nb").contains("one line"));
        assert!(!doing("Writing the guide").contains("text"));
        let nothing = saying(None, None, None);
        assert!(nothing.contains("with --issue"), "{nothing}");
        let alone = saying(None, None, Some("minion"));
        assert!(alone.contains("needs one"), "{alone}");
        let bad = saying(None, Some("47"), Some("a b"));
        assert!(bad.contains("subagent's id"), "{bad}");
        let issue = saying(None, Some("47"), Some("minion"));
        assert!(
            !issue.contains("--issue") && !issue.contains("id"),
            "{issue}"
        );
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
