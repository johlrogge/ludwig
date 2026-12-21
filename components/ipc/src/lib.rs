//! Requests from the CLI to the daemon, over an NNG request/reply socket. Every reply
//! is immediate: a client that waits for an answer asks again.

mod client;
mod server;

use bus::{MessageId, Sender};
use serde::{Deserialize, Serialize};

pub use client::{Client, ClientError};
pub use server::{Server, ServerError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    Say { sender: Sender, text: String },
    Ask { sender: Sender, text: String },
    AnswerTo(MessageId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    /// The message is recorded.
    Posted(MessageId),
    /// The question's answer; `None` while it is open.
    Answer(Option<String>),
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
                Request::AnswerTo(id) => Reply::Answer(Some(format!("answer {id}"))),
            })
        });
        test(&Client::new(address));
        stop.stop();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn replies_come_back_typed() {
        with_server("inproc://typed", |client| {
            assert_eq!(client.ask(sender(), "?".into()).unwrap(), id("7"));
            assert_eq!(
                client.answer_to(id("7")).unwrap(),
                Some("answer 7".to_owned())
            );
            let refused = client.say(sender(), "hello".into()).unwrap_err();
            assert_eq!(refused.to_string(), "no: hello");
        });
    }

    #[test]
    fn a_malformed_request_is_refused_and_the_server_goes_on() {
        with_server("inproc://malformed", |client| {
            let reply = client.exchange(b"nonsense").unwrap();
            assert!(matches!(reply, Reply::Refused(_)), "{reply:?}");
            assert!(client.ask(sender(), "?".into()).is_ok());
        });
    }

    #[test]
    fn a_reply_of_the_wrong_kind_is_an_error() {
        let server = Server::listen("inproc://wrong-kind").unwrap();
        let stop = server.stopper();
        let serving = thread::spawn(move || server.run(|_| Reply::Answer(None)));
        let result = Client::new("inproc://wrong-kind").ask(sender(), "?".into());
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
                assert!(client.ask(sender(), "?".into()).is_ok());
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
            assert!(client.ask(sender(), "?".into()).is_ok());
        });
        assert!(!path.exists());
    }
}
