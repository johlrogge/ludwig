//! Requests from the CLI to the daemon, over an NNG request/reply socket. A reply doesn't
//! wait for anybody's answer: a client that does asks again. What takes time, for systemd,
//! git or the disk, holds up nothing else.

mod client;
mod server;

use attachment::{File, LIMIT};
use bus::{Answer, ErrandId, Incoming, MessageId, RepoName, RunResult, SendKey, Sender, WaitsOn};
use issue::IssueNumber;
use runner::{Conversation, RunId};
use serde::{Deserialize, Serialize};
use sessions::{Missed, Reported};

pub use client::{Client, ClientError};
pub use server::{Responder, Server, ServerError, Stopper};

/// The largest request or reply, in bytes. NNG drops the connection over a larger one.
const MAX_MESSAGE: usize = 8 << 20;

// Room for the files in Base64, and a megabyte for the names and the text.
const _: () = assert!(LIMIT.div_ceil(3) * 4 + 1_000_000 <= MAX_MESSAGE);

/// How a daemon of any version begins its refusal of what it can't read.
const UNREADABLE: &str = "the daemon can't read this request";

/// What goes over the socket. Before there were calls, a request went by itself, and none
/// was called `session` or `operator`: a command and a daemon from either side of that
/// never take each other's words for something else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Call {
    Session {
        /// Only a claim, until the door that the call came through has let it in.
        from: Sender,
        what: Request,
    },
    /// From the operator, in a terminal.
    Operator(Command),
}

impl Call {
    /// What is asked, by name, for the daemon's output: never what it carries.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Session { what, .. } => match what {
                Request::Say { .. } => "say",
                Request::Ask { .. } => "ask",
                Request::Show { .. } => "show",
                Request::Blocked { .. } => "blocked",
                Request::Unblocked { .. } => "unblocked",
                Request::AnswerTo(_) => "answer_to",
                Request::Arrive => "arrive",
                Request::NextMessage => "next_message",
                Request::Take(_) => "take",
                Request::Unanswered => "unanswered",
                Request::Reply { .. } => "reply",
                Request::Files(_) => "files",
                Request::Guide => "guide",
                Request::Doing(_) => "doing",
                Request::OnIssue { .. } => "on_issue",
                Request::Told { .. } => "told",
                Request::Listening => "listening",
                Request::Run { .. } => "run",
                Request::RunResult(_) => "run_result",
                Request::Commands => "commands",
            },
            Self::Operator(command) => match command {
                Command::Start { .. } => "start",
                Command::Stop { .. } => "stop",
                Command::Run(_) => "run_now",
                Command::RunAnswer { .. } => "run_answer",
            },
        }
    }
}

/// What a session can ask for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    Say {
        /// The operator unless it names a repo.
        to: Option<RepoName>,
        text: String,
        /// An issue of the sender's repo, here and below. A command from before issues
        /// sends none.
        #[serde(default)]
        issue: Option<IssueNumber>,
        /// The send's key, here and below, the same in every try of it, so that a try
        /// after one whose reply was lost records nothing again. A command from before
        /// keys sends none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<SendKey>,
    },
    Ask {
        /// The operator unless it names a repo.
        to: Option<RepoName>,
        text: String,
        files: Vec<File>,
        #[serde(default)]
        issue: Option<IssueNumber>,
        /// The answers it offers, if it has no parts; the daemon checks them. A command
        /// from before options sends none.
        #[serde(default)]
        options: Vec<String>,
        /// Its parts, if it has several; the daemon checks them and refuses them with
        /// `options`. A command from before parts sends none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        parts: Vec<PartRequest>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<SendKey>,
    },
    Show {
        text: String,
        files: Vec<File>,
        #[serde(default)]
        issue: Option<IssueNumber>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<SendKey>,
    },
    /// The session's repo can't go on, why, and what it waits on.
    Blocked {
        reason: String,
        issue: Option<IssueNumber>,
        #[serde(default, skip_serializing_if = "WaitsOn::is_something")]
        on: WaitsOn,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<SendKey>,
    },
    /// The session's repo goes on; with an issue, only a block about that issue ends.
    Unblocked {
        issue: Option<IssueNumber>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<SendKey>,
    },
    /// Where a question or a document of the session's repo stands.
    AnswerTo(MessageId),
    /// The session is there, though it has nothing to say yet.
    Arrive,
    /// The oldest message to the session's repo that nobody has taken. The session that gets
    /// it takes it once it has printed it.
    NextMessage,
    Take(MessageId),
    /// What the session's repo took but still has to answer.
    Unanswered,
    Reply {
        item: MessageId,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<SendKey>,
    },
    /// The files of a message to or from the session's repo.
    Files(MessageId),
    /// How sessions work with Ludwig, as the daemon that runs has it.
    Guide,
    /// What the session does now, until it says a status or is blocked. Never stored.
    Doing(String),
    /// The local issue of its repo that the session, or its subagent `agent`, works on
    /// now; until the issue is done, or the session ends. Never stored.
    OnIssue {
        issue: IssueNumber,
        agent: Option<String>,
        /// What it does as well, as with `Doing`: both are taken, or neither.
        text: Option<String>,
    },
    /// What Claude Code's hooks tell of the session. Only a repo's own door takes it.
    /// Never stored.
    Told {
        reported: Reported,
        /// One more for each report that the session tried, so that the daemon tells which
        /// didn't reach it.
        sequence: u64,
        /// What the session counted as missed since it started: the daemon goes by it for
        /// what was missed before it heard from the session.
        missed: Option<Missed>,
    },
    /// Whether a `ludwig inbox` of the session's repo waits for its next message now. Only
    /// a repo's own door takes it, for a session whose hooks report during the run that
    /// Ludwig started: for any other the daemon can't tell.
    Listening,
    /// Run one of the commands that the operator's list gives the session's repo, with
    /// these values in its slots. Only a repo's own door takes it. The reply comes at once;
    /// the run may first wait for the operator.
    Run {
        name: String,
        values: Vec<String>,
    },
    /// Where a run of the session's repo stands. Its output is given once.
    RunResult(ErrandId),
    /// The commands that the operator's list gives the session's repo. Only a repo's own
    /// door takes it.
    Commands,
}

impl Request {
    /// The key of a send, if it gave one. Nothing checks its shape but the daemon that
    /// takes the request.
    pub fn key(&self) -> Option<&SendKey> {
        match self {
            Self::Say { key, .. }
            | Self::Ask { key, .. }
            | Self::Show { key, .. }
            | Self::Blocked { key, .. }
            | Self::Unblocked { key, .. }
            | Self::Reply { key, .. } => key.as_ref(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    /// Start the session of a repo on the operator's list.
    Start {
        repo: RepoName,
        conversation: Conversation,
    },
    /// Begin to end this run, and never a newer one.
    Stop { repo: RepoName, run: RunId },
    /// What Ludwig runs for the repo now.
    Run(RepoName),
    /// The operator's yes or no to a run that a session asked for.
    RunAnswer { id: ErrandId, run: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    /// The message to the operator is recorded.
    Posted(MessageId),
    /// The message to a repo is recorded. Told apart from the above, so that a daemon
    /// from before repos, which ignores the address, doesn't pass for one that sent it.
    Sent(Sent),
    /// What was asked for is recorded.
    Done,
    /// Whether the session's repo was blocked, so that the block ended.
    Unblocked {
        ended: bool,
    },
    /// Messages to a repo, oldest first.
    Inbox(Vec<Incoming>),
    /// Whether a session of the repo waits for its next message now.
    Listening(bool),
    Files(Vec<File>),
    /// Where a question or a document stands.
    Answer(Answer),
    Run(RunNow),
    Guide(Guide),
    /// The run was asked for; it may wait for the operator.
    RunStarted(ErrandId),
    RunResult(RunResult),
    /// The commands of the session's repo, by name.
    Commands(Vec<Listed>),
    /// Nothing was done, and why.
    Refused(String),
}

/// A part of a question, as a session asks it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartRequest {
    pub text: String,
    /// The answers it offers.
    #[serde(default)]
    pub options: Vec<String>,
}

/// A message that was sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    pub id: MessageId,
    /// The repos that were ever heard from; empty for a message to the operator.
    pub known_repos: Vec<RepoName>,
}

/// How sessions work with Ludwig.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guide {
    /// Markdown.
    pub text: String,
    /// Changes whenever the text does.
    pub version: String,
}

/// A command that a repo may run with a secret, as the operator's list has it. Never the
/// secret, nor its id or variable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    pub name: String,
    /// Where the program is, which runs.
    pub program: String,
    pub args: Vec<ListedArg>,
    /// Runs without the operator saying yes each time: on a checkout, only while its files
    /// are the tree that he last approved for it.
    pub standing: bool,
    /// The branch and paths that it runs on, as they are committed, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout: Option<(String, Vec<String>)>,
}

/// An argument of a [`Listed`] command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListedArg {
    /// Given as it is.
    Fixed(String),
    /// A slot for a number, with its label.
    Number(String),
    /// A slot for one of these.
    Choice(Vec<String>),
}

/// What Ludwig runs for a repo now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunNow {
    Nothing,
    Running {
        run: RunId,
        processes: usize,
        /// What it uses, ready to show.
        memory: String,
    },
    /// It was ended, but these are still there.
    LeftBehind {
        processes: usize,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::lost;
    use bus::Ask;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    fn id(id: &str) -> MessageId {
        id.parse().unwrap()
    }

    fn sender() -> Sender {
        Sender {
            id: "session-a".parse().unwrap(),
            dir: "/projects/ludwig".into(),
            repo: "ludwig".parse().unwrap(),
        }
    }

    fn key() -> SendKey {
        SendKey::from_bytes([7; bus::KEY_BYTES])
    }

    fn running() -> RunNow {
        RunNow::Running {
            run: RunId("run-1".into()),
            processes: 14,
            memory: "1.2 GB".into(),
        }
    }

    /// Run `test` against a server with canned replies.
    fn with_server(address: &str, test: impl FnOnce(&Client)) {
        let server = Server::listen(address).unwrap();
        let stop = server.stopper();
        let serving = thread::spawn(move || {
            server.run(|call, responder| {
                responder.reply(&match call {
                    Call::Session { from, .. } if from != sender() => {
                        Reply::Refused("no: who?".into())
                    }
                    Call::Session { what, .. } => answered(what),
                    Call::Operator(command) => obeyed(command),
                })
            })
        });
        test(&Client::new(address));
        stop.stop();
        serving.join().unwrap().unwrap();
    }

    fn answered(request: Request) -> Reply {
        match request {
            Request::Say { text, issue, .. } => Reply::Refused(format!("no: {text} {issue:?}")),
            Request::Ask { options, .. } if !options.is_empty() => {
                Reply::Refused(format!("no: {options:?}"))
            }
            Request::Ask { parts, .. } if !parts.is_empty() => {
                let parts: Vec<_> = parts.iter().map(|p| (&p.text, &p.options)).collect();
                Reply::Refused(format!("no: {parts:?}"))
            }
            Request::Ask { to: None, .. } => Reply::Posted("7".parse().unwrap()),
            Request::Ask { to: Some(to), .. } => Reply::Sent(Sent {
                id: "8".parse().unwrap(),
                known_repos: vec![to],
            }),
            Request::Show { files, .. } => Reply::Refused(format!(
                "no: {} of {} bytes",
                files[0].name,
                files[0].contents.len()
            )),
            Request::AnswerTo(id) => Reply::Answer(Answer::Closed {
                reply: Some(format!("answer {id}")),
                amended: false,
            }),
            Request::NextMessage | Request::Unanswered => Reply::Inbox(vec![]),
            Request::Files(_) => Reply::Files(vec![file(3)]),
            Request::Arrive | Request::Take(_) => Reply::Done,
            Request::Guide => Reply::Guide(guide()),
            Request::Doing(text) => Reply::Refused(format!("no: {text}")),
            Request::OnIssue { issue, agent, text } => {
                Reply::Refused(format!("no: {issue} by {agent:?}: {text:?}"))
            }
            Request::Told {
                reported,
                sequence,
                missed,
            } => match (reported, sequence, missed) {
                (Reported::Started, 1, None) => Reply::Done,
                other => Reply::Refused(format!("no: {other:?}")),
            },
            Request::Unblocked { issue, .. } => Reply::Unblocked {
                ended: issue.is_some(),
            },
            Request::Blocked {
                reason,
                issue,
                on,
                key,
            } => Reply::Refused(format!("no: {reason} {issue:?} {on} {key:?}")),
            Request::Reply { text, .. } => Reply::Refused(format!("no: {text}")),
            Request::Run { .. } => Reply::RunStarted("1".parse().unwrap()),
            Request::RunResult(_) => Reply::RunResult(RunResult::Open),
            Request::Commands => Reply::Commands(vec![]),
            Request::Listening => Reply::Listening(true),
        }
    }

    fn obeyed(command: Command) -> Reply {
        match command {
            Command::Start { conversation, .. } => match conversation {
                Conversation::New => Reply::Done,
                Conversation::Latest => Reply::Refused("no: it runs".into()),
            },
            Command::Stop { run, .. } => Reply::Refused(format!("no: {}", run.0)),
            Command::Run(_) => Reply::Run(running()),
            Command::RunAnswer { .. } => Reply::Done,
        }
    }

    fn guide() -> Guide {
        Guide {
            text: "# Working with Ludwig".into(),
            version: "abc".into(),
        }
    }

    fn file(size: usize) -> File {
        File {
            name: "big.png".into(),
            contents: vec![0xff; size],
        }
    }

    #[test]
    fn replies_come_back_typed() {
        with_server("inproc://typed", |client| {
            assert_eq!(
                client
                    .ask(sender(), Ask::new(None, "?"), vec![], key())
                    .unwrap()
                    .id,
                id("7")
            );
            assert_eq!(
                client.answer_to(sender(), id("7")).unwrap(),
                Answer::Closed {
                    reply: Some("answer 7".to_owned()),
                    amended: false,
                }
            );
            let issue = Some("13".parse().unwrap());
            let refused = client
                .say(sender(), None, "hello".into(), issue, key())
                .unwrap_err();
            assert_eq!(refused.to_string(), "no: hello Some(IssueNumber(13))");

            let repo = || sender().repo;
            let sent = client.ask(sender(), Ask::new(Some(repo()), "?"), vec![], key());
            let known_repos = vec![repo()];
            assert_eq!(
                sent.unwrap(),
                Sent {
                    id: id("8"),
                    known_repos
                }
            );
            let options = ["Yes", "No"].map(str::to_owned).into();
            let ask = Ask {
                parts: bus::Parts::new(options, vec![]).unwrap(),
                ..Ask::new(None, "?")
            };
            let refused = client.ask(sender(), ask, vec![], key()).unwrap_err();
            assert_eq!(refused.to_string(), r#"no: ["Yes", "No"]"#);
            let parts = vec![("Who?".into(), vec![]), ("Port?".into(), vec!["80".into()])];
            let ask = Ask {
                parts: bus::Parts::new(vec![], parts).unwrap(),
                ..Ask::new(None, "?")
            };
            let refused = client.ask(sender(), ask, vec![], key()).unwrap_err();
            assert_eq!(
                refused.to_string(),
                r#"no: [("Who?", []), ("Port?", ["80"])]"#
            );
            client.arrive(sender()).unwrap();
            assert_eq!(client.guide(sender()).unwrap(), guide());
            let refused = client.doing(sender(), "Testing".into()).unwrap_err();
            assert_eq!(refused.to_string(), "no: Testing");
            let (on, agent) = ("47".parse().unwrap(), Some("x".into()));
            let refused = client.on_issue(sender(), on, agent, Some("Testing".into()));
            assert_eq!(
                refused.unwrap_err().to_string(),
                r#"no: #47 by Some("x"): Some("Testing")"#
            );
            client.told(sender(), Reported::Started, 1, None).unwrap();
            assert!(client.listening(sender()).unwrap());
            let since = "2026-12-22T14:02:00Z".parse().unwrap();
            let missed = Some(Missed { count: 3, since });
            let refused = client
                .told(sender(), Reported::Ended, 4, missed)
                .unwrap_err();
            assert!(
                refused
                    .to_string()
                    .starts_with("no: (Ended, 4, Some(Missed")
            );
            let on = WaitsOn::Repo("utsikt".parse().unwrap());
            let refused = client
                .blocked(sender(), "No network".into(), issue, on, key())
                .unwrap_err();
            assert_eq!(
                refused.to_string(),
                format!(
                    "no: No network Some(IssueNumber(13)) utsikt Some({:?})",
                    key()
                )
            );
            assert!(!client.unblocked(sender(), None, key()).unwrap());
            assert!(client.unblocked(sender(), issue, key()).unwrap());
            client.take(sender(), id("7")).unwrap();
            assert_eq!(client.next_message(sender()).unwrap(), None);
            assert_eq!(client.unanswered(sender()).unwrap(), []);
            assert_eq!(client.files(sender(), id("7")).unwrap(), [file(3)]);
            let refused = client
                .reply(sender(), id("7"), "80".into(), key())
                .unwrap_err();
            assert_eq!(refused.to_string(), "no: 80");

            client.start(repo(), Conversation::New).unwrap();
            let refused = client.start(repo(), Conversation::Latest).unwrap_err();
            assert_eq!(refused.to_string(), "no: it runs");
            let refused = client.stop(repo(), RunId("run-1".into())).unwrap_err();
            assert_eq!(refused.to_string(), "no: run-1");
            let run = client.run_command(sender(), "ci".into(), vec!["42".into()]);
            let run = run.unwrap();
            assert_eq!(run, "1".parse().unwrap());
            assert_eq!(client.run_result(sender(), run).unwrap(), RunResult::Open);
            assert_eq!(client.commands(sender()).unwrap(), []);
            client.answer_run(run, true).unwrap();
            assert_eq!(client.run(repo()).unwrap(), running());
        });
    }

    #[test]
    fn what_a_run_printed_goes_as_base64() {
        let done = Reply::RunResult(RunResult::Done {
            exit: 1,
            output: b"failed\n".to_vec(),
            truncated: true,
        });
        let wire = serde_json::to_string(&done).unwrap();
        assert_eq!(
            wire,
            r#"{"run_result":{"done":{"exit":1,"output":"ZmFpbGVkCg==","truncated":true}}}"#
        );
        assert_eq!(serde_json::from_str::<Reply>(&wire).unwrap(), done);
        let run = Request::Run {
            name: "ci".into(),
            values: vec!["42".into()],
        };
        let wire = serde_json::to_string(&run).unwrap();
        assert_eq!(wire, r#"{"run":{"name":"ci","values":["42"]}}"#);
        let answer = serde_json::to_string(&Command::RunAnswer {
            id: "3".parse().unwrap(),
            run: false,
        });
        assert_eq!(answer.unwrap(), r#"{"run_answer":{"id":3,"run":false}}"#);
    }

    #[test]
    fn a_send_carries_its_key() {
        let say = Request::Say {
            to: None,
            text: "Hi".into(),
            issue: None,
            key: Some(key()),
        };
        let wire = serde_json::to_string(&say).unwrap();
        let key = "07".repeat(bus::KEY_BYTES);
        let expected = format!(r#"{{"say":{{"to":null,"text":"Hi","issue":null,"key":"{key}"}}}}"#);
        assert_eq!(wire, expected);
        assert_eq!(serde_json::from_str::<Request>(&wire).unwrap(), say);
    }

    #[test]
    fn files_up_to_the_limit_fit_in_a_message() {
        let dir = tempfile::tempdir().unwrap();
        let socket_file = format!("ipc://{}/ludwig.sock", dir.path().display());
        for address in ["inproc://large", &socket_file] {
            with_server(address, |client| {
                let show =
                    |size| client.show(sender(), String::new(), vec![file(size)], None, key());
                let refused = show(LIMIT).unwrap_err();
                assert_eq!(refused.to_string(), "no: big.png of 5000000 bytes");
                assert!(matches!(show(MAX_MESSAGE), Err(ClientError::TooLarge)));
            });
        }
    }

    #[test]
    fn a_malformed_request_is_refused_and_the_server_goes_on() {
        with_server("inproc://malformed", |client| {
            let reply = client
                .exchange(Duration::from_secs(5), b"nonsense")
                .unwrap();
            assert!(matches!(reply, Reply::Refused(_)), "{reply:?}");
            assert!(
                client
                    .ask(sender(), Ask::new(None, "?"), vec![], key())
                    .is_ok()
            );
        });
    }

    /// Requests as they were before there were calls. A command from then may still run.
    #[test]
    fn a_command_from_before_calls_is_refused_and_told_why() {
        let who = r#"{"id":"a","dir":"/projects/a","repo":"a"}"#;
        with_server("inproc://old-command", |client| {
            for old in [
                format!(r#"{{"say":{{"sender":{who},"to":null,"text":"Hi"}}}}"#),
                format!(r#"{{"ask":{{"sender":{who},"to":null,"text":"?","files":[]}}}}"#),
                format!(r#"{{"arrive":{who}}}"#),
                format!(r#"{{"take":{{"sender":{who},"message":1}}}}"#),
                format!(r#"{{"reply":{{"sender":{who},"item":1,"text":"Yes"}}}}"#),
                r#"{"next_message":"a"}"#.into(),
                r#"{"unanswered":"a"}"#.into(),
                r#"{"answer_to":1}"#.into(),
                r#"{"start":{"repo":"a","conversation":"new"}}"#.into(),
                r#"{"stop":{"repo":"a","run":"run-1"}}"#.into(),
                r#"{"run":"a"}"#.into(),
            ] {
                let reply = client.exchange(Duration::from_secs(5), old.as_bytes());
                let Reply::Refused(why) = reply.unwrap() else {
                    panic!("{old} was read");
                };
                assert!(why.contains("another version of ludwig"), "{why}");
                assert!(why.contains("nothing was done"), "{why}");
            }
        });
    }

    #[test]
    fn a_request_from_before_issues_options_and_parts_still_reads() {
        let who = r#"{"id":"a","dir":"/projects/a","repo":"a"}"#;
        for (old, read) in [
            (
                r#"{"say":{"to":null,"text":"Hi"}}"#,
                Request::Say {
                    to: None,
                    text: "Hi".into(),
                    issue: None,
                    key: None,
                },
            ),
            (
                r#"{"ask":{"to":"b","text":"?","files":[]}}"#,
                Request::Ask {
                    to: Some("b".parse().unwrap()),
                    text: "?".into(),
                    files: vec![],
                    issue: None,
                    options: vec![],
                    parts: vec![],
                    key: None,
                },
            ),
            (
                r#"{"show":{"text":"","files":[]}}"#,
                Request::Show {
                    text: String::new(),
                    files: vec![],
                    issue: None,
                    key: None,
                },
            ),
        ] {
            let call = format!(r#"{{"session":{{"from":{who},"what":{old}}}}}"#);
            let call: Call = serde_json::from_str(&call).unwrap();
            let Call::Session { what, .. } = call else {
                panic!("{call:?}");
            };
            assert_eq!(what, read);
        }
    }

    #[test]
    fn a_daemon_from_before_calls_is_told_apart() {
        let server = Server::listen("inproc://old-daemon").unwrap();
        let stop = server.stopper();
        let serving = thread::spawn(move || {
            let why = "the daemon can't read this request: unknown variant `session`";
            server.run(|_, responder| responder.reply(&Reply::Refused(why.into())))
        });
        let error = Client::new("inproc://old-daemon")
            .arrive(sender())
            .unwrap_err();
        assert!(matches!(error, ClientError::OtherVersion(_)), "{error}");
        assert!(!error.is_down());
        assert!(error.to_string().contains("nothing was done"), "{error}");
        stop.stop();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn a_reply_that_takes_time_holds_up_no_other() {
        let server = Server::listen("inproc://slow").unwrap();
        let stop = server.stopper();
        let (kept, keep) = mpsc::channel();
        let serving = thread::spawn(move || {
            server.run(|call, responder| match call {
                Call::Operator(Command::Start { .. }) => kept.send(responder).unwrap(),
                _ => responder.reply(&Reply::Done),
            })
        });
        let client = || Client::new("inproc://slow");
        thread::scope(|scope| {
            let starting = scope.spawn(|| client().start(sender().repo, Conversation::New));
            let slow = keep.recv().unwrap();
            client().arrive(sender()).unwrap();
            client().arrive(sender()).unwrap();
            assert!(!starting.is_finished());
            slow.reply(&Reply::Done);
            starting.join().unwrap().unwrap();
        });
        stop.stop();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn a_reply_of_the_wrong_kind_is_an_error() {
        let server = Server::listen("inproc://wrong-kind").unwrap();
        let stop = server.stopper();
        let serving = thread::spawn(move || {
            let open = Reply::Answer(Answer::Open { later: false });
            server.run(|_, responder| responder.reply(&open))
        });
        let client = Client::new("inproc://wrong-kind");
        let result = client.ask(sender(), Ask::new(None, "?"), vec![], key());
        assert!(matches!(result, Err(ClientError::Unexpected(_))));
        stop.stop();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn a_daemon_that_ignores_the_address_did_not_send_the_message() {
        let server = Server::listen("inproc://no-repos").unwrap();
        let stop = server.stopper();
        let serving = thread::spawn(move || {
            let posted = Reply::Posted("7".parse().unwrap());
            server.run(|_, responder| responder.reply(&posted))
        });
        let to = Some(sender().repo);
        let result = Client::new("inproc://no-repos").say(sender(), to, "Hi".into(), None, key());
        assert!(matches!(result, Err(ClientError::Unexpected(_))));
        stop.stop();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn a_missing_daemon_is_told_apart() {
        for address in ["inproc://nobody", "ipc:///nonexistent/ludwig.sock"] {
            let result = Client::new(address).answer_to(sender(), id("1"));
            assert!(matches!(result, Err(ClientError::NotRunning)), "{result:?}");
            assert!(result.unwrap_err().is_down());
        }
        assert!(ClientError::Lost(nng::Error::ConnectionReset).is_down());
        assert!(!lost(nng::Error::TimedOut).is_down());
    }

    #[test]
    fn a_stopped_daemon_is_a_missing_one() {
        with_server("inproc://stopped", |_| {});
        let result = Client::new("inproc://stopped").answer_to(sender(), id("1"));
        assert!(matches!(result, Err(ClientError::NotRunning)), "{result:?}");
    }

    #[test]
    fn a_second_server_fails_without_disturbing_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let socket_file = format!("ipc://{}/ludwig.sock", dir.path().display());
        for address in ["inproc://taken", &socket_file] {
            with_server(address, |client| {
                let second = Server::listen(address);
                assert!(matches!(second, Err(ServerError::InUse(_))));
                assert!(
                    client
                        .ask(sender(), Ask::new(None, "?"), vec![], key())
                        .is_ok()
                );
            });
        }
    }

    #[test]
    fn a_socket_file_left_by_a_crash_is_replaced_and_later_removed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ludwig.sock");
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        assert!(path.exists());

        with_server(&format!("ipc://{}", path.display()), |client| {
            assert!(
                client
                    .ask(sender(), Ask::new(None, "?"), vec![], key())
                    .is_ok()
            );
        });
        assert!(!path.exists());
    }
}
