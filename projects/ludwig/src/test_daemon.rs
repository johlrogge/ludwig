//! A daemon to talk to in tests, over a real socket, with canned replies.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use bus::{Answer, Incoming, Sender, Wants};
use ipc::{Call, Reply, Request, Server, ServerError, Stopper};

/// What the daemons at an address were asked to do, across restarts.
#[derive(Debug, Default)]
pub struct Counted {
    asked: AtomicUsize,
    taken: AtomicUsize,
}

impl Counted {
    pub fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }

    pub fn taken(&self) -> usize {
        self.taken.load(Ordering::SeqCst)
    }
}

pub struct Daemon {
    stopper: Stopper,
    serving: thread::JoinHandle<Result<(), ServerError>>,
}

impl Daemon {
    pub fn stop(self) {
        self.stopper.stop();
        self.serving.join().unwrap().unwrap();
    }
}

pub fn sender() -> Sender {
    Sender {
        id: "a".parse().unwrap(),
        repo: "ludwig".parse().unwrap(),
        dir: "/projects/ludwig".into(),
    }
}

/// Message 9, from the operator, which the daemon always has next.
pub fn message() -> Incoming {
    Incoming {
        id: "9".parse().unwrap(),
        from: None,
        proven: true,
        text: "Hi".into(),
        files: vec![],
        wants: Wants::Nothing,
    }
}

/// A daemon at `address` until it is stopped: it gives question 7 to every question, the
/// same answer to every wait for it, and [`message`] to every wait for a message; nothing
/// is unanswered. It counts the questions and the takes.
pub fn daemon(address: &str, answer: &Answer, counted: &Arc<Counted>) -> Daemon {
    let server = Server::listen(address).unwrap();
    let stopper = server.stopper();
    let (answer, counted) = (answer.clone(), counted.clone());
    let serving = thread::spawn(move || {
        server.run(|call, responder| {
            let Call::Session { what, .. } = call else {
                panic!("{call:?}")
            };
            responder.reply(&match what {
                Request::Ask { .. } => {
                    counted.asked.fetch_add(1, Ordering::SeqCst);
                    Reply::Posted("7".parse().unwrap())
                }
                Request::AnswerTo(_) => Reply::Answer(answer.clone()),
                Request::Arrive => Reply::Done,
                Request::NextMessage => Reply::Inbox(vec![message()]),
                Request::Unanswered => Reply::Inbox(vec![]),
                Request::Take(_) => {
                    counted.taken.fetch_add(1, Ordering::SeqCst);
                    Reply::Done
                }
                other => panic!("{other:?}"),
            })
        })
    });
    Daemon { stopper, serving }
}
