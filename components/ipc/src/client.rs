use std::time::Duration;

use attachment::File;
use bus::{
    Answer, Ask, ErrandId, Incoming, MessageId, RepoName, RunResult, SendKey, Sender, WaitsOn,
};
use issue::IssueNumber;
use nng::options::protocol::reqrep::ResendTime;
use nng::options::{Options, RecvMaxSize, RecvTimeout, SendTimeout};
use nng::{Error, Protocol, Socket};
use runner::{Conversation, RunId};
use sessions::{Missed, Reported};

use crate::{
    Call, Command, Guide, Listed, MAX_MESSAGE, PartRequest, Reply, Request, RunNow, Sent,
    UNREADABLE,
};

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
    /// It is there, but stuck: it may or may not have done what was asked.
    #[error(
        "the ludwig daemon didn't reply in time ({0}), so it may or may not have done what was asked; it is up, but stuck: tell the operator"
    )]
    NoReply(Error),
    /// A send was made again, with its key, for as long as a send is, and no daemon
    /// replied: it may or may not be recorded.
    #[error(
        "the ludwig daemon is stuck: no reply came in {}s of sending again, so this may or may \
         not be recorded, and running the same command again may record it twice: tell the \
         operator. The last try: {last}",
        tried.as_secs()
    )]
    GaveUp {
        tried: Duration,
        last: Box<ClientError>,
    },
    #[error("cannot talk to the ludwig daemon: {0}")]
    Transport(Error),
    #[error("the message is too large: at most {} MiB, files included", MAX_MESSAGE >> 20)]
    TooLarge,
    #[error("{0}")]
    Refused(String),
    #[error(
        "the ludwig daemon is another version than this command, so nothing was done; the \
         operator restarts it to put the new version to use. It said: {0}"
    )]
    OtherVersion(String),
    #[error("the ludwig daemon sent an unexpected reply: {0}")]
    Unexpected(String),
}

impl ClientError {
    /// The daemon isn't there to reply, now: it is down, or went away before it replied.
    /// It may be back in a while. One that is there but doesn't reply isn't down.
    pub fn is_down(&self) -> bool {
        matches!(self, Self::NotRunning | Self::Lost(_))
    }
}

/// Connects anew for every request, so a daemon that is gone is noticed at once.
pub struct Client {
    address: String,
    /// For each request of a session.
    limit: Duration,
}

impl Client {
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            address: address.into(),
            limit: TIMEOUT,
        }
    }

    /// The same, but a session's request is given up if sending it, or then its reply,
    /// takes longer than `limit`.
    pub fn within(self, limit: Duration) -> Self {
        Self { limit, ..self }
    }

    /// To the operator, unless `to` names a repo. `issue` is one of the sender's repo,
    /// here and below.
    pub fn say(
        &self,
        sender: Sender,
        to: Option<RepoName>,
        text: String,
        issue: Option<IssueNumber>,
        key: SendKey,
    ) -> Result<Sent, ClientError> {
        let to_repo = to.is_some();
        let key = Some(key);
        let request = Request::Say {
            to,
            text,
            issue,
            key,
        };
        sent(to_repo, self.request(sender, request)?)
    }

    /// To the operator, unless `to` names a repo. Every try of one send gives the same
    /// `key`, here and below, so that it is recorded once.
    pub fn ask(
        &self,
        sender: Sender,
        ask: Ask,
        files: Vec<File>,
        key: SendKey,
    ) -> Result<Sent, ClientError> {
        let Ask {
            to,
            text,
            issue,
            parts,
        } = ask;
        let to_repo = to.is_some();
        let (options, parts) = parts.written();
        let part = |part: bus::Part| PartRequest {
            text: part.text,
            options: part.options.into_vec(),
        };
        let request = Request::Ask {
            to,
            text,
            files,
            issue,
            options: options.into_vec(),
            parts: parts.into_iter().map(part).collect(),
            key: Some(key),
        };
        sent(to_repo, self.request(sender, request)?)
    }

    pub fn show(
        &self,
        sender: Sender,
        text: String,
        files: Vec<File>,
        issue: Option<IssueNumber>,
        key: SendKey,
    ) -> Result<MessageId, ClientError> {
        let key = Some(key);
        let request = Request::Show {
            text,
            files,
            issue,
            key,
        };
        match self.request(sender, request)? {
            Reply::Posted(id) => Ok(id),
            other => Err(unexpected(other)),
        }
    }

    /// The session's repo can't go on, why, and what it waits on.
    pub fn blocked(
        &self,
        sender: Sender,
        reason: String,
        issue: Option<IssueNumber>,
        on: WaitsOn,
        key: SendKey,
    ) -> Result<(), ClientError> {
        let key = Some(key);
        let blocked = Request::Blocked {
            reason,
            issue,
            on,
            key,
        };
        done(self.request(sender, blocked)?)
    }

    /// The session's repo goes on: whether it was blocked, so that the block ended.
    pub fn unblocked(
        &self,
        sender: Sender,
        issue: Option<IssueNumber>,
        key: SendKey,
    ) -> Result<bool, ClientError> {
        let key = Some(key);
        match self.request(sender, Request::Unblocked { issue, key })? {
            Reply::Unblocked { ended } => Ok(ended),
            other => Err(unexpected(other)),
        }
    }

    /// Say that the session is there.
    pub fn arrive(&self, sender: Sender) -> Result<(), ClientError> {
        done(self.request(sender, Request::Arrive)?)
    }

    /// How sessions work with Ludwig, as the daemon that runs has it.
    pub fn guide(&self, sender: Sender) -> Result<Guide, ClientError> {
        match self.request(sender, Request::Guide)? {
            Reply::Guide(guide) => Ok(guide),
            other => Err(unexpected(other)),
        }
    }

    /// Say what the session does now.
    pub fn doing(&self, sender: Sender, text: String) -> Result<(), ClientError> {
        done(self.request(sender, Request::Doing(text))?)
    }

    /// Say which issue of its repo the session, or its subagent `agent`, works on now, and
    /// with a text what it does too: both are taken, or neither.
    pub fn on_issue(
        &self,
        sender: Sender,
        issue: IssueNumber,
        agent: Option<String>,
        text: Option<String>,
    ) -> Result<(), ClientError> {
        let request = Request::OnIssue { issue, agent, text };
        done(self.request(sender, request)?)
    }

    /// What Claude Code's hooks tell of the session, and what didn't get through before.
    pub fn told(
        &self,
        sender: Sender,
        reported: Reported,
        sequence: u64,
        missed: Option<Missed>,
    ) -> Result<(), ClientError> {
        let told = Request::Told {
            reported,
            sequence,
            missed,
        };
        done(self.request(sender, told)?)
    }

    /// Whether a session of the sender's repo waits for its next message now.
    pub fn listening(&self, sender: Sender) -> Result<bool, ClientError> {
        match self.request(sender, Request::Listening)? {
            Reply::Listening(listening) => Ok(listening),
            other => Err(unexpected(other)),
        }
    }

    /// The next message to the sender's repo, if there is one. The session that got it
    /// [takes](Self::take) it once it has printed it.
    pub fn next_message(&self, sender: Sender) -> Result<Option<Incoming>, ClientError> {
        let messages = inbox(self.request(sender, Request::NextMessage)?)?;
        Ok(messages.into_iter().next())
    }

    pub fn take(&self, sender: Sender, message: MessageId) -> Result<(), ClientError> {
        done(self.request(sender, Request::Take(message))?)
    }

    /// What the sender's repo took but still has to answer.
    pub fn unanswered(&self, sender: Sender) -> Result<Vec<Incoming>, ClientError> {
        inbox(self.request(sender, Request::Unanswered)?)
    }

    /// Reply to a message to the sender's repo.
    pub fn reply(
        &self,
        sender: Sender,
        item: MessageId,
        text: String,
        key: SendKey,
    ) -> Result<(), ClientError> {
        let key = Some(key);
        done(self.request(sender, Request::Reply { item, text, key })?)
    }

    /// The files of a message to or from the sender's repo.
    pub fn files(&self, sender: Sender, item: MessageId) -> Result<Vec<File>, ClientError> {
        match self.request(sender, Request::Files(item))? {
            Reply::Files(files) => Ok(files),
            other => Err(unexpected(other)),
        }
    }

    /// Where a question or a document of the sender's repo stands.
    pub fn answer_to(&self, sender: Sender, item: MessageId) -> Result<Answer, ClientError> {
        match self.request(sender, Request::AnswerTo(item))? {
            Reply::Answer(answer) => Ok(answer),
            other => Err(unexpected(other)),
        }
    }

    /// Start the session of a repo on the operator's list.
    pub fn start(&self, repo: RepoName, conversation: Conversation) -> Result<(), ClientError> {
        done(self.command(Command::Start { repo, conversation })?)
    }

    /// Begin to end this run, and never a newer one. It is gone once [`run`](Self::run) says
    /// so.
    pub fn stop(&self, repo: RepoName, run: RunId) -> Result<(), ClientError> {
        done(self.command(Command::Stop { repo, run })?)
    }

    /// What Ludwig runs for the repo now.
    pub fn run(&self, repo: RepoName) -> Result<RunNow, ClientError> {
        match self.command(Command::Run(repo))? {
            Reply::Run(run) => Ok(run),
            other => Err(unexpected(other)),
        }
    }

    /// Ask for a run of one of the commands of the sender's repo, with `values` in its
    /// slots. It may wait for the operator: [`run_result`](Self::run_result) tells.
    pub fn run_command(
        &self,
        sender: Sender,
        name: String,
        values: Vec<String>,
    ) -> Result<ErrandId, ClientError> {
        match self.request(sender, Request::Run { name, values })? {
            Reply::RunStarted(id) => Ok(id),
            other => Err(unexpected(other)),
        }
    }

    /// Where a run of the sender's repo stands. What it printed is given once.
    pub fn run_result(&self, sender: Sender, id: ErrandId) -> Result<RunResult, ClientError> {
        match self.request(sender, Request::RunResult(id))? {
            Reply::RunResult(result) => Ok(result),
            other => Err(unexpected(other)),
        }
    }

    /// The commands that the operator's list gives the sender's repo.
    pub fn commands(&self, sender: Sender) -> Result<Vec<Listed>, ClientError> {
        match self.request(sender, Request::Commands)? {
            Reply::Commands(commands) => Ok(commands),
            other => Err(unexpected(other)),
        }
    }

    /// The operator's yes or no to a run that waits for it.
    pub fn answer_run(&self, id: ErrandId, run: bool) -> Result<(), ClientError> {
        done(self.command(Command::RunAnswer { id, run })?)
    }

    fn request(&self, from: Sender, what: Request) -> Result<Reply, ClientError> {
        self.call(self.limit, &Call::Session { from, what })
    }

    fn command(&self, command: Command) -> Result<Reply, ClientError> {
        self.call(SYSTEMD_TIMEOUT, &Call::Operator(command))
    }

    fn call(&self, limit: Duration, call: &Call) -> Result<Reply, ClientError> {
        let call = serde_json::to_vec(call).expect("a call is plain data");
        self.exchange(limit, &call)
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
            .and_then(|()| socket.set_opt::<SendTimeout>(Some(TIMEOUT.min(limit))))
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

fn inbox(reply: Reply) -> Result<Vec<Incoming>, ClientError> {
    match reply {
        Reply::Inbox(inbox) => Ok(inbox),
        other => Err(unexpected(other)),
    }
}

fn unexpected(reply: Reply) -> ClientError {
    match reply {
        Reply::Refused(why) if why.starts_with(UNREADABLE) => ClientError::OtherVersion(why),
        Reply::Refused(why) => ClientError::Refused(why),
        other => ClientError::Unexpected(format!("{other:?}")),
    }
}

pub(crate) fn lost(error: Error) -> ClientError {
    match error {
        Error::ConnectionReset | Error::Closed => ClientError::Lost(error),
        Error::TimedOut => ClientError::NoReply(error),
        other => ClientError::Transport(other),
    }
}
