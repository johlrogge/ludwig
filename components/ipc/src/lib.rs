//! Requests from the CLI to the daemon, over an NNG request/reply socket. Every reply
//! is immediate: a client that waits for an answer asks again.

mod client;
mod server;

use attachment::{File, LIMIT};
use bus::{Answer, MessageId, Sender};
use serde::{Deserialize, Serialize};

pub use client::{Client, ClientError};
pub use server::{Server, ServerError};

/// The largest request or reply, in bytes. NNG drops the connection over a larger one.
const MAX_MESSAGE: usize = 8 << 20;

// Room for the files in Base64, and a megabyte for the names and the text.
const _: () = assert!(LIMIT.div_ceil(3) * 4 + 1_000_000 <= MAX_MESSAGE);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    Say {
        sender: Sender,
        text: String,
    },
    Ask {
        sender: Sender,
        text: String,
        files: Vec<File>,
    },
    Show {
        sender: Sender,
        text: String,
        files: Vec<File>,
    },
    AnswerTo(MessageId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    /// The message is recorded.
    Posted(MessageId),
    /// Where a question or a document stands.
    Answer(Answer),
    /// Nothing was done, and why.
    Refused(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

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

    /// Run `test` against a server with canned replies.
    fn with_server(address: &str, test: impl FnOnce(&Client)) {
        let server = Server::listen(address).unwrap();
        let stop = server.stopper();
        let serving = thread::spawn(move || {
            server.run(|request| match request {
                Request::Say { text, .. } => Reply::Refused(format!("no: {text}")),
                Request::Ask { .. } => Reply::Posted("7".parse().unwrap()),
                Request::Show { files, .. } => Reply::Refused(format!(
                    "no: {} of {} bytes",
                    files[0].name,
                    files[0].contents.len()
                )),
                Request::AnswerTo(id) => Reply::Answer(Answer::Closed {
                    reply: Some(format!("answer {id}")),
                }),
            })
        });
        test(&Client::new(address));
        stop.stop();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn replies_come_back_typed() {
        with_server("inproc://typed", |client| {
            assert_eq!(client.ask(sender(), "?".into(), vec![]).unwrap(), id("7"));
            assert_eq!(
                client.answer_to(id("7")).unwrap(),
                Answer::Closed {
                    reply: Some("answer 7".to_owned())
                }
            );
            let refused = client.say(sender(), "hello".into()).unwrap_err();
            assert_eq!(refused.to_string(), "no: hello");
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
            let reply = client.exchange(b"nonsense").unwrap();
            assert!(matches!(reply, Reply::Refused(_)), "{reply:?}");
            assert!(client.ask(sender(), "?".into(), vec![]).is_ok());
        });
    }

    #[test]
    fn a_reply_of_the_wrong_kind_is_an_error() {
        let server = Server::listen("inproc://wrong-kind").unwrap();
        let stop = server.stopper();
        let serving =
            thread::spawn(move || server.run(|_| Reply::Answer(Answer::Open { later: false })));
        let result = Client::new("inproc://wrong-kind").ask(sender(), "?".into(), vec![]);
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
                assert!(client.ask(sender(), "?".into(), vec![]).is_ok());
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
            assert!(client.ask(sender(), "?".into(), vec![]).is_ok());
        });
        assert!(!path.exists());
    }
}
