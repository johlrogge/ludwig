//! A daemon to talk to in tests, over a real socket, with canned replies.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use bus::{Answer, Incoming, Sender, Wants};
use ipc::{Call, Guide, Reply, Request, Server, ServerError, Stopper};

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
        ludwig: false,
        proven: true,
        text: "Hi".into(),
        files: vec![],
        wants: Wants::Nothing,
    }
}

/// A daemon at `address` until it is stopped: it gives question 7 to every question, the
/// same answer to every wait for it, and [`message`] to every wait for a message; nothing
/// is unanswered. It counts the questions and the takes. Its guide is version 1.
pub fn daemon(address: &str, answer: &Answer, counted: &Arc<Counted>) -> Daemon {
    let canned = Canned {
        answer: answer.clone(),
        guide: Some("1".into()),
        message: true,
        unanswered: vec![],
    };
    daemon_with(address, canned, counted)
}

/// What a test daemon replies.
pub struct Canned {
    pub answer: Answer,
    /// The version of its guide; `None` for a daemon from before guides.
    pub guide: Option<String>,
    /// Whether it has [`message`] for every wait for a message, or nothing.
    pub message: bool,
    /// What the repo took and has not answered.
    pub unanswered: Vec<Incoming>,
}

pub fn daemon_with(address: &str, canned: Canned, counted: &Arc<Counted>) -> Daemon {
    let server = Server::listen(address).unwrap();
    let stopper = server.stopper();
    let counted = counted.clone();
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
                Request::AnswerTo(_) => Reply::Answer(canned.answer.clone()),
                Request::Arrive => Reply::Done,
                Request::NextMessage => {
                    Reply::Inbox(canned.message.then(message).into_iter().collect())
                }
                Request::Unanswered => Reply::Inbox(canned.unanswered.clone()),
                Request::Take(_) => {
                    counted.taken.fetch_add(1, Ordering::SeqCst);
                    Reply::Done
                }
                Request::Guide => match &canned.guide {
                    Some(version) => Reply::Guide(Guide {
                        text: "# Guide\n".into(),
                        version: version.clone(),
                    }),
                    None => Reply::Refused(
                        "the daemon can't read this request, so nothing was done: \
                         unknown variant `guide`"
                            .into(),
                    ),
                },
                other => panic!("{other:?}"),
            })
        })
    });
    Daemon { stopper, serving }
}
