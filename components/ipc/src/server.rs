use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::sync::{Arc, Mutex, mpsc};

use nng::options::{Options, RecvMaxSize};
use nng::{Aio, AioResult, Context, Error, Message, Protocol, Socket};

use crate::{Call, MAX_MESSAGE, Reply, UNREADABLE};

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("another ludwig daemon is listening on {0}")]
    InUse(String),
    #[error("cannot listen on {address}: {cause}")]
    Listen { address: String, cause: Error },
    #[error("cannot lock {path}: {cause}")]
    Lock { path: String, cause: io::Error },
    #[error("the socket failed: {0}")]
    Socket(Error),
}

pub struct Server {
    socket: Arc<Closable>,
    /// Held for as long as the server lives; only a socket file has one.
    _lock: Option<File>,
}

/// Stops a [`Server`] from another thread.
pub struct Stopper(Arc<Closable>);

impl Stopper {
    /// Close the socket, which also removes its file.
    pub fn stop(&self) {
        self.0.close();
    }
}

/// A socket whose contexts are never opened while it closes: NNG 1.4 can lose track of such
/// a context, and then waits for it for good.
struct Closable {
    socket: Socket,
    closed: Mutex<bool>,
}

impl Closable {
    fn context(&self) -> Result<Context, Error> {
        let closed = self.closed.lock().expect("closing a socket panicked");
        if *closed {
            return Err(Error::Closed);
        }
        Context::new(&self.socket)
    }

    fn close(&self) {
        let mut closed = self.closed.lock().expect("opening a context panicked");
        *closed = true;
        self.socket.close();
    }
}

impl Server {
    /// NNG replaces a socket file that nobody listens on, left behind by a crash. To
    /// find out, it connects to the socket and hangs up, and a live NNG listener stops
    /// accepting after that. So a lock file next to the socket keeps a second server
    /// from getting that far.
    pub fn listen(address: &str) -> Result<Self, ServerError> {
        let failed = |cause| ServerError::Listen {
            address: address.to_owned(),
            cause,
        };
        let lock = address
            .strip_prefix("ipc://")
            .map(|path| lock(address, format!("{path}.lock")))
            .transpose()?;
        let socket = Socket::new(Protocol::Rep0).map_err(failed)?;
        socket.set_opt::<RecvMaxSize>(MAX_MESSAGE).map_err(failed)?;
        socket.listen(address).map_err(|e| match e {
            Error::AddressInUse => ServerError::InUse(address.to_owned()),
            other => failed(other),
        })?;
        let closed = Mutex::new(false);
        Ok(Self {
            socket: Arc::new(Closable { socket, closed }),
            _lock: lock,
        })
    }

    pub fn stopper(&self) -> Stopper {
        Stopper(self.socket.clone())
    }

    /// Hand over calls, one at a time, until stopped. `handle` must return quickly: it
    /// gives what takes time to another thread, together with the [`Responder`].
    pub fn run(self, mut handle: impl FnMut(Call, Responder)) -> Result<(), ServerError> {
        loop {
            // Each request has a context of its own, so replies can come in any order.
            let request = self.socket.context().and_then(|context| {
                let request = received(&context)?;
                Ok((request, Responder(context)))
            });
            let (request, responder) = match request {
                Ok(request) => request,
                Err(Error::Closed) => return Ok(()),
                Err(other) => return Err(ServerError::Socket(other)),
            };
            match serde_json::from_slice(&request) {
                Ok(call) => handle(call, responder),
                Err(e) => {
                    let why = format!(
                        "{UNREADABLE}, so nothing was done: the command is probably from \
                         another version of ludwig than the daemon ({e})"
                    );
                    responder.reply(&Reply::Refused(why));
                }
            }
        }
    }
}

/// Where the reply to one request goes.
pub struct Responder(Context);

impl Responder {
    /// A client that has gone away doesn't get it, and neither does one of a daemon that is
    /// stopping. Both notice by themselves.
    pub fn reply(self, reply: &Reply) {
        let reply = serde_json::to_vec(reply).expect("a reply is plain data");
        let _ = finished(|aio| {
            let sent = self.0.send(aio, reply.as_slice());
            sent.map_err(|(_, error)| error)
        });
    }
}

fn received(context: &Context) -> Result<Message, Error> {
    match finished(|aio| context.recv(aio))? {
        AioResult::Recv(message) => message,
        // What was started is a receive.
        _ => Err(Error::IncorrectState),
    }
}

/// Start an operation and wait for its end.
fn finished(start: impl FnOnce(&Aio) -> Result<(), Error>) -> Result<AioResult, Error> {
    let (ended, end) = mpsc::channel();
    // The callback hands its own handle over too. If it dropped the last one, NNG would
    // wait there for the callback to end, for good.
    let aio = Aio::new(move |aio, result| {
        let _ = ended.send((aio, result));
    })?;
    start(&aio)?;
    let (_aio, result) = end.recv().map_err(|_| Error::Canceled)?;
    Ok(result)
}

fn lock(address: &str, path: String) -> Result<File, ServerError> {
    let locked = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(TryLockError::Error)
        .and_then(|file| file.try_lock().map(|()| file));
    locked.map_err(|e| match e {
        TryLockError::WouldBlock => ServerError::InUse(address.to_owned()),
        TryLockError::Error(cause) => ServerError::Lock { path, cause },
    })
}
