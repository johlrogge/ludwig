use std::fs::{File, OpenOptions, TryLockError};
use std::io;

use nng::options::{Options, RecvMaxSize};
use nng::{Error, Protocol, Socket};

use crate::{MAX_MESSAGE, Reply, Request};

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
    socket: Socket,
    /// Held for as long as the server lives; only a socket file has one.
    _lock: Option<File>,
}

/// Stops a [`Server`] from another thread.
pub struct Stopper(Socket);

impl Stopper {
    /// Close the socket, which also removes its file.
    pub fn stop(&self) {
        self.0.close();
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
        Ok(Self {
            socket,
            _lock: lock,
        })
    }

    pub fn stopper(&self) -> Stopper {
        Stopper(self.socket.clone())
    }

    /// Reply to requests, one at a time, until stopped.
    pub fn run(self, mut handle: impl FnMut(Request) -> Reply) -> Result<(), ServerError> {
        loop {
            let request = match self.socket.recv() {
                Ok(request) => request,
                Err(Error::Closed) => return Ok(()),
                Err(other) => return Err(ServerError::Socket(other)),
            };
            let reply = match serde_json::from_slice(&request) {
                Ok(request) => handle(request),
                Err(e) => Reply::Refused(format!("the daemon can't read this request: {e}")),
            };
            let reply = serde_json::to_vec(&reply).expect("a reply is plain data");
            match self.socket.send(reply.as_slice()) {
                Ok(()) => {}
                Err((_, Error::Closed)) => return Ok(()),
                Err((_, other)) => return Err(ServerError::Socket(other)),
            }
        }
    }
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
