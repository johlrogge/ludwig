use std::time::Duration;

use attachment::File;
use bus::{Answer, MessageId, RepoName, Sender};
use nng::options::protocol::reqrep::ResendTime;
use nng::options::{Options, RecvMaxSize, RecvTimeout, SendTimeout};
use nng::{Error, Protocol, Socket};
use runner::{Conversation, RunId};

use crate::{Inbox, MAX_MESSAGE, Reply, Request, RunNow, Sent};

/// Most replies are immediate, so this only bounds a daemon that hangs.
const TIMEOUT: Duration = Duration::from_secs(5);

/// What needs systemd takes as long as the daemon gives systemd, and may wait for another
/// start.
const SYSTEMD_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error(
        "the ludwig daemon isn't running; the operator starts it by entering ludwig's devenv shell"
    )]
    NotRunning,
    /// It may or may not have done what was asked.
    #[error(
        "lost the ludwig daemon before it replied ({0}); once it is back, `ludwig answer <id>` or `ludwig inbox` resumes a wait"
    )]
    Lost(Error),
    #[error("cannot talk to the ludwig daemon: {0}")]
    Transport(Error),
    #[error("the message is too large: at most {} MiB, files included", MAX_MESSAGE >> 20)]
    TooLarge,
    #[error("{0}")]
    Refused(String),
    #[error("the ludwig daemon sent an unexpected reply: {0}")]
    Unexpected(String),
}

/// Connects anew for every request, so a daemon that is gone is noticed at once.
pub struct Client {
    address: String,
}

impl Client {
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            address: address.into(),
        }
    }

    /// To the operator, unless `to` names a repo.
    pub fn say(
        &self,
        sender: Sender,
        to: Option<RepoName>,
        text: String,
    ) -> Result<Sent, ClientError> {
        let to_repo = to.is_some();
        sent(to_repo, self.request(&Request::Say { sender, to, text })?)
    }

    /// To the operator, unless `to` names a repo.
    pub fn ask(
        &self,
        sender: Sender,
        to: Option<RepoName>,
        text: String,
        files: Vec<File>,
    ) -> Result<Sent, ClientError> {
        let to_repo = to.is_some();
        let request = Request::Ask {
            sender,
            to,
            text,
            files,
        };
        sent(to_repo, self.request(&request)?)
    }

    pub fn show(
        &self,
        sender: Sender,
        text: String,
        files: Vec<File>,
    ) -> Result<MessageId, ClientError> {
        let request = Request::Show {
            sender,
            text,
            files,
        };
        match self.request(&request)? {
            Reply::Posted(id) => Ok(id),
            other => Err(unexpected(other)),
        }
    }

    /// Say that the session is there.
    pub fn arrive(&self, sender: Sender) -> Result<(), ClientError> {
        done(self.request(&Request::Arrive(sender))?)
    }

    /// The next message to the repo, if there is one. The session that got it
    /// [takes](Self::take) it once it has printed it.
    pub fn next_message(&self, repo: RepoName) -> Result<Inbox, ClientError> {
        inbox(self.request(&Request::NextMessage(repo))?)
    }

    pub fn take(&self, sender: Sender, message: MessageId) -> Result<(), ClientError> {
        done(self.request(&Request::Take { sender, message })?)
    }

    /// What the repo took but still has to answer.
    pub fn unanswered(&self, repo: RepoName) -> Result<Inbox, ClientError> {
        inbox(self.request(&Request::Unanswered(repo))?)
    }

    /// Reply to a message to the sender's repo.
    pub fn reply(&self, sender: Sender, item: MessageId, text: String) -> Result<(), ClientError> {
        done(self.request(&Request::Reply { sender, item, text })?)
    }

    /// Where a question or a document stands.
    pub fn answer_to(&self, item: MessageId) -> Result<Answer, ClientError> {
        match self.request(&Request::AnswerTo(item))? {
            Reply::Answer(answer) => Ok(answer),
            other => Err(unexpected(other)),
        }
    }

    /// Start the session of a repo on the operator's list.
    pub fn start(&self, repo: RepoName, conversation: Conversation) -> Result<(), ClientError> {
        let request = Request::Start { repo, conversation };
        done(self.request_within(SYSTEMD_TIMEOUT, &request)?)
    }

    /// Begin to end this run, and never a newer one. It is gone once [`run`](Self::run) says
    /// so.
    pub fn stop(&self, repo: RepoName, run: RunId) -> Result<(), ClientError> {
        let request = Request::Stop { repo, run };
        done(self.request_within(SYSTEMD_TIMEOUT, &request)?)
    }

    /// What Ludwig runs for the repo now.
    pub fn run(&self, repo: RepoName) -> Result<RunNow, ClientError> {
        match self.request_within(SYSTEMD_TIMEOUT, &Request::Run(repo))? {
            Reply::Run(run) => Ok(run),
            other => Err(unexpected(other)),
        }
    }

    fn request(&self, request: &Request) -> Result<Reply, ClientError> {
        self.request_within(TIMEOUT, request)
    }

    fn request_within(&self, limit: Duration, request: &Request) -> Result<Reply, ClientError> {
        let request = serde_json::to_vec(request).expect("a request is plain data");
        self.exchange(limit, &request)
    }

    pub(crate) fn exchange(&self, limit: Duration, request: &[u8]) -> Result<Reply, ClientError> {
        if request.len() > MAX_MESSAGE {
            return Err(ClientError::TooLarge);
        }
        let socket = self.connect(limit)?;
        socket.send(request).map_err(|(_, e)| lost(e))?;
        let reply = socket.recv().map_err(lost)?;
        serde_json::from_slice(&reply).map_err(|e| ClientError::Unexpected(e.to_string()))
    }

    fn connect(&self, limit: Duration) -> Result<Socket, ClientError> {
        let socket = Socket::new(Protocol::Req0).map_err(ClientError::Transport)?;
        // NNG would otherwise send the request again after a lost connection, and a
        // question could be recorded twice.
        socket
            .set_opt::<ResendTime>(None)
            .and_then(|()| socket.set_opt::<RecvMaxSize>(MAX_MESSAGE))
            .and_then(|()| socket.set_opt::<SendTimeout>(Some(TIMEOUT)))
            .and_then(|()| socket.set_opt::<RecvTimeout>(Some(limit)))
            .map_err(ClientError::Transport)?;
        socket.dial(&self.address).map_err(|e| match e {
            Error::ConnectionRefused | Error::EntryNotFound => ClientError::NotRunning,
            other => ClientError::Transport(other),
        })?;
        Ok(socket)
    }
}

fn sent(to_repo: bool, reply: Reply) -> Result<Sent, ClientError> {
    match reply {
        Reply::Posted(id) if !to_repo => Ok(Sent {
            id,
            known_repos: Vec::new(),
        }),
        Reply::Sent(sent) if to_repo => Ok(sent),
        other => Err(unexpected(other)),
    }
}

fn done(reply: Reply) -> Result<(), ClientError> {
    match reply {
        Reply::Done => Ok(()),
        other => Err(unexpected(other)),
    }
}

fn inbox(reply: Reply) -> Result<Inbox, ClientError> {
    match reply {
        Reply::Inbox(inbox) => Ok(inbox),
        other => Err(unexpected(other)),
    }
}

fn unexpected(reply: Reply) -> ClientError {
    match reply {
        Reply::Refused(why) => ClientError::Refused(why),
        other => ClientError::Unexpected(format!("{other:?}")),
    }
}

fn lost(error: Error) -> ClientError {
    match error {
        Error::TimedOut | Error::ConnectionReset | Error::Closed => ClientError::Lost(error),
        other => ClientError::Transport(other),
    }
}
