use std::time::Duration;

use attachment::File;
use bus::{Answer, MessageId, Sender};
use nng::options::protocol::reqrep::ResendTime;
use nng::options::{Options, RecvMaxSize, RecvTimeout, SendTimeout};
use nng::{Error, Protocol, Socket};

use crate::{MAX_MESSAGE, Reply, Request};

/// Replies are immediate, so this only bounds a daemon that hangs.
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error(
        "the ludwig daemon isn't running; the operator starts it by entering ludwig's devenv shell"
    )]
    NotRunning,
    /// It may or may not have done what was asked.
    #[error(
        "lost the ludwig daemon before it replied ({0}); once it is back, `ludwig answer <id>` resumes a wait"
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

    pub fn say(&self, sender: Sender, text: String) -> Result<MessageId, ClientError> {
        posted(self.request(&Request::Say { sender, text })?)
    }

    pub fn ask(
        &self,
        sender: Sender,
        text: String,
        files: Vec<File>,
    ) -> Result<MessageId, ClientError> {
        posted(self.request(&Request::Ask {
            sender,
            text,
            files,
        })?)
    }

    pub fn show(
        &self,
        sender: Sender,
        text: String,
        files: Vec<File>,
    ) -> Result<MessageId, ClientError> {
        posted(self.request(&Request::Show {
            sender,
            text,
            files,
        })?)
    }

    /// Where a question or a document stands.
    pub fn answer_to(&self, item: MessageId) -> Result<Answer, ClientError> {
        match self.request(&Request::AnswerTo(item))? {
            Reply::Answer(answer) => Ok(answer),
            other => Err(unexpected(other)),
        }
    }

    fn request(&self, request: &Request) -> Result<Reply, ClientError> {
        let request = serde_json::to_vec(request).expect("a request is plain data");
        self.exchange(&request)
    }

    pub(crate) fn exchange(&self, request: &[u8]) -> Result<Reply, ClientError> {
        if request.len() > MAX_MESSAGE {
            return Err(ClientError::TooLarge);
        }
        let socket = self.connect()?;
        socket.send(request).map_err(|(_, e)| lost(e))?;
        let reply = socket.recv().map_err(lost)?;
        serde_json::from_slice(&reply).map_err(|e| ClientError::Unexpected(e.to_string()))
    }

    fn connect(&self) -> Result<Socket, ClientError> {
        let socket = Socket::new(Protocol::Req0).map_err(ClientError::Transport)?;
        // NNG would otherwise send the request again after a lost connection, and a
        // question could be recorded twice.
        socket
            .set_opt::<ResendTime>(None)
            .and_then(|()| socket.set_opt::<RecvMaxSize>(MAX_MESSAGE))
            .and_then(|()| socket.set_opt::<SendTimeout>(Some(TIMEOUT)))
            .and_then(|()| socket.set_opt::<RecvTimeout>(Some(TIMEOUT)))
            .map_err(ClientError::Transport)?;
        socket.dial(&self.address).map_err(|e| match e {
            Error::ConnectionRefused | Error::EntryNotFound => ClientError::NotRunning,
            other => ClientError::Transport(other),
        })?;
        Ok(socket)
    }
}

fn posted(reply: Reply) -> Result<MessageId, ClientError> {
    match reply {
        Reply::Posted(id) => Ok(id),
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
