//! Requests from the CLI to the daemon, over an NNG request/reply socket. A reply doesn't
//! wait for anybody's answer: a client that does asks again. Only what needs systemd takes
//! time, and it holds up nothing else.

mod client;
mod server;

use attachment::{File, LIMIT};
use bus::{Answer, Incoming, MessageId, RepoName, Sender};
use runner::{Conversation, RunId};
use serde::{Deserialize, Serialize};

pub use client::{Client, ClientError};
pub use server::{Responder, Server, ServerError};

/// The largest request or reply, in bytes. NNG drops the connection over a larger one.
const MAX_MESSAGE: usize = 8 << 20;

// Room for the files in Base64, and a megabyte for the names and the text.
const _: () = assert!(LIMIT.div_ceil(3) * 4 + 1_000_000 <= MAX_MESSAGE);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    Say {
        sender: Sender,
        /// The operator unless it names a repo.
        to: Option<RepoName>,
        text: String,
    },
    Ask {
        sender: Sender,
        /// The operator unless it names a repo.
        to: Option<RepoName>,
        text: String,
        files: Vec<File>,
    },
    Show {
        sender: Sender,
        text: String,
        files: Vec<File>,
    },
    AnswerTo(MessageId),
    /// The session is there, though it has nothing to say yet.
    Arrive(Sender),
    /// The oldest message to the repo that nobody has taken. The session that gets it
    /// takes it once it has printed it.
    NextMessage(RepoName),
    Take {
        sender: Sender,
        message: MessageId,
    },
    /// What the repo took but still has to answer.
    Unanswered(RepoName),
    Reply {
        sender: Sender,
        item: MessageId,
        text: String,
    },
    /// Start the session of a repo on the operator's list.
    Start {
        repo: RepoName,
        conversation: Conversation,
    },
    /// Begin to end this run, and never a newer one.
    Stop {
        repo: RepoName,
        run: RunId,
    },
    /// What Ludwig runs for the repo now.
    Run(RepoName),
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
    Inbox(Inbox),
    /// Where a question or a document stands.
    Answer(Answer),
    Run(RunNow),
    /// Nothing was done, and why.
    Refused(String),
}

/// A message that was sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    pub id: MessageId,
    /// The repos that were ever heard from; empty for a message to the operator.
    pub known_repos: Vec<RepoName>,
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

/// Messages to a repo, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inbox {
    /// Where the daemon serves the messages' files, on 127.0.0.1.
    pub port: u16,
    pub messages: Vec<Incoming>,
}

#[cfg(test)]
mod tests {
    use super::*;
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
            server.run(|request, responder| {
                responder.reply(&match request {
                    Request::Say { text, .. } => Reply::Refused(format!("no: {text}")),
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
                    }),
                    Request::NextMessage(_) | Request::Unanswered(_) => Reply::Inbox(Inbox {
                        port: 6000,
                        messages: vec![],
                    }),
                    Request::Arrive(_) | Request::Take { .. } => Reply::Done,
                    Request::Reply { text, .. } => Reply::Refused(format!("no: {text}")),
                    Request::Start { conversation, .. } => match conversation {
                        Conversation::New => Reply::Done,
                        Conversation::Latest => Reply::Refused("no: it runs".into()),
                    },
                    Request::Stop { run, .. } => Reply::Refused(format!("no: {}", run.0)),
                    Request::Run(_) => Reply::Run(running()),
                })
            })
        });
        test(&Client::new(address));
        stop.stop();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn replies_come_back_typed() {
        with_server("inproc://typed", |client| {
            assert_eq!(
                client.ask(sender(), None, "?".into(), vec![]).unwrap().id,
                id("7")
            );
            assert_eq!(
                client.answer_to(id("7")).unwrap(),
                Answer::Closed {
                    reply: Some("answer 7".to_owned())
                }
            );
            let refused = client.say(sender(), None, "hello".into()).unwrap_err();
            assert_eq!(refused.to_string(), "no: hello");

            let repo = || sender().repo;
            let sent = client.ask(sender(), Some(repo()), "?".into(), vec![]);
            let known_repos = vec![repo()];
            assert_eq!(
                sent.unwrap(),
                Sent {
                    id: id("8"),
                    known_repos
                }
            );
            client.arrive(sender()).unwrap();
            client.take(sender(), id("7")).unwrap();
            for inbox in [client.next_message(repo()), client.unanswered(repo())] {
                assert_eq!(inbox.unwrap().port, 6000);
            }
            let refused = client.reply(sender(), id("7"), "80".into()).unwrap_err();
            assert_eq!(refused.to_string(), "no: 80");

            client.start(repo(), Conversation::New).unwrap();
            let refused = client.start(repo(), Conversation::Latest).unwrap_err();
            assert_eq!(refused.to_string(), "no: it runs");
            let refused = client.stop(repo(), RunId("run-1".into())).unwrap_err();
            assert_eq!(refused.to_string(), "no: run-1");
            assert_eq!(client.run(repo()).unwrap(), running());
        });
    }

    #[test]
    fn files_up_to_the_limit_fit_in_a_message() {
        let dir = tempfile::tempdir().unwrap();
        let socket_file = format!("ipc://{}/ludwig.sock", dir.path().display());
        for address in ["inproc://large", &socket_file] {
            with_server(address, |client| {
                let show = |size| {
                    let file = File {
                        name: "big.png".into(),
                        contents: vec![0xff; size],
                    };
                    client.show(sender(), String::new(), vec![file])
                };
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
            assert!(client.ask(sender(), None, "?".into(), vec![]).is_ok());
        });
    }

    #[test]
    fn a_reply_that_takes_time_holds_up_no_other() {
        let server = Server::listen("inproc://slow").unwrap();
        let stop = server.stopper();
        let (kept, keep) = mpsc::channel();
        let serving = thread::spawn(move || {
            server.run(|request, responder| match request {
                Request::Start { .. } => kept.send(responder).unwrap(),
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
        let result = Client::new("inproc://wrong-kind").ask(sender(), None, "?".into(), vec![]);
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
        let result = Client::new("inproc://no-repos").say(sender(), to, "Hi".into());
        assert!(matches!(result, Err(ClientError::Unexpected(_))));
        stop.stop();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn a_missing_daemon_is_told_apart() {
        for address in ["inproc://nobody", "ipc:///nonexistent/ludwig.sock"] {
            let result = Client::new(address).answer_to(id("1"));
            assert!(matches!(result, Err(ClientError::NotRunning)), "{result:?}");
        }
    }

    #[test]
    fn a_stopped_daemon_is_a_missing_one() {
        with_server("inproc://stopped", |_| {});
        let result = Client::new("inproc://stopped").answer_to(id("1"));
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
                assert!(client.ask(sender(), None, "?".into(), vec![]).is_ok());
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
            assert!(client.ask(sender(), None, "?".into(), vec![]).is_ok());
        });
        assert!(!path.exists());
    }
}
