//! The page on the network: only when the operator's `page.json` asks for it, only over
//! HTTPS, and for paired devices only (`web::Door::Lan`).

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use time::OffsetDateTime;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

/// How long a device has to finish the handshake.
const HANDSHAKE: Duration = Duration::from_secs(10);

/// How many handshakes may go on at once. A connection past that is closed at once, so
/// that no number of them that never finish can hold up memory or a paired device for long.
const HANDSHAKES: usize = 32;

/// What `page.json` says: `{"port": 5840}`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    port: u16,
}

/// The network door, ready to serve.
pub struct Lan {
    pub listener: TlsListener,
    pub door: web::Door,
    /// What the page on this computer shows to pair a device.
    pub network: web::Network,
    /// Where a device finds the page.
    pub url: String,
    /// What the door serves, to renew while it runs.
    pub certificate: tls::Certificate,
}

/// The network door, if `page.json` asks for one, with its certificates from `tls_dir`.
/// What stands in its way is an error; then there is none.
pub async fn open(settings: &Path, tls_dir: &Path) -> Result<Option<Lan>, String> {
    let in_file = |why: String| format!("{}: {why}", settings.display());
    let port = match std::fs::read_to_string(settings) {
        Ok(text) => match serde_json::from_str::<Settings>(&text) {
            Ok(Settings { port: 0 }) => return Err(in_file("the port must not be 0".into())),
            Ok(Settings { port }) => port,
            Err(e) => return Err(in_file(e.to_string())),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(in_file(e.to_string())),
    };
    let names = names(&hostname());
    let tls = tls::load_or_make(tls_dir, &names).map_err(|e| e.to_string())?;
    let mut config = tls.config;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let tcp = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
        .await
        .map_err(|e| format!("cannot listen on port {port} of the network: {e}"))?;
    let port = tcp.local_addr().map_err(|e| e.to_string())?.port();
    let url = format!("https://{}:{port}/", names[0]);
    Ok(Some(Lan {
        listener: TlsListener::new(tcp, TlsAcceptor::from(Arc::new(config)), HANDSHAKES),
        door: web::Door::Lan {
            names: names.clone(),
            port,
        },
        network: web::Network {
            pair_url: format!("{url}pair"),
            ca_pem: tls.ca_pem,
            fingerprint: tls.fingerprint.to_string(),
        },
        url,
        certificate: tls.certificate,
    }))
}

/// Renew the certificate if it is due; what is wrong, if anything, for the page to show.
pub fn renew(certificate: &tls::Certificate, now: OffsetDateTime) -> Option<String> {
    let renewed = certificate.renew_at(now);
    let not_after = certificate.not_after();
    let expires = |when: &str| {
        let at = chrono::DateTime::from_timestamp(not_after.unix_timestamp(), 0);
        let at = at.map(|at| at.with_timezone(&chrono::Local).format("%-d %b %Y %H:%M"));
        let at = at.map_or_else(|| not_after.to_string(), |at| at.to_string());
        format!("the network door's certificate {when} {at}")
    };
    let soon = not_after - now <= tls::RENEW_BEFORE;
    match renewed {
        Err(e) if not_after <= now => {
            Some(format!("{}; it can't be renewed: {e}", expires("expired")))
        }
        Err(e) => Some(format!("{}; it can't be renewed: {e}", expires("expires"))),
        Ok(_) if soon => Some(expires("expires")),
        Ok(_) => None,
    }
}

/// This computer's name, as `.local` gives it on the network: the first label, in
/// lowercase.
fn hostname() -> String {
    let uname = rustix::system::uname();
    let name = uname.nodename().to_string_lossy();
    name.split('.').next().unwrap_or_default().to_lowercase()
}

/// `<host>.local` first, then `ludwig.local`, which slice S2 publishes.
fn names(host: &str) -> Vec<String> {
    let own = format!("{host}.local");
    let ludwig = "ludwig.local".to_owned();
    if host.is_empty() || own == ludwig {
        return vec![ludwig];
    }
    vec![own, ludwig]
}

/// Accepts connections and does their handshakes beside each other, so that a device that
/// is slow to finish one holds up no other.
pub struct TlsListener {
    address: SocketAddr,
    ready: mpsc::Receiver<(TlsStream<TcpStream>, SocketAddr)>,
    accepting: JoinHandle<()>,
}

impl TlsListener {
    fn new(tcp: TcpListener, acceptor: TlsAcceptor, handshakes: usize) -> Self {
        let address = tcp.local_addr().expect("a bound listener has an address");
        let (done, ready) = mpsc::channel(16);
        let handshakes = Arc::new(Semaphore::new(handshakes));
        let accepting = tokio::spawn(async move {
            loop {
                let (stream, from) = match tcp.accept().await {
                    Ok(accepted) => accepted,
                    // Such as too many open files: they may be closed by then.
                    Err(_) => {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    }
                };
                // Dropped, which closes it.
                let Ok(turn) = handshakes.clone().try_acquire_owned() else {
                    continue;
                };
                let (acceptor, done) = (acceptor.clone(), done.clone());
                tokio::spawn(async move {
                    let _turn = turn;
                    let shaken = tokio::time::timeout(HANDSHAKE, acceptor.accept(stream)).await;
                    if let Ok(Ok(stream)) = shaken {
                        let _ = done.send((stream, from)).await;
                    }
                });
            }
        });
        Self {
            address,
            ready,
            accepting,
        }
    }
}

impl axum::serve::Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.ready.recv().await {
            Some(ready) => ready,
            // Only when accepting has ended, which is when this is dropped.
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.address)
    }
}

impl Drop for TlsListener {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_are_this_computers_and_ludwigs() {
        assert_eq!(names("desk"), ["desk.local", "ludwig.local"]);
        assert_eq!(names("ludwig"), ["ludwig.local"]);
        assert_eq!(names(""), ["ludwig.local"]);
    }

    #[tokio::test]
    async fn handshakes_past_the_limit_are_closed_at_once() {
        use tokio::io::AsyncReadExt;
        let dir = tempfile::tempdir().unwrap();
        let tls = tls::load_or_make(dir.path(), &["test.local".into()]).unwrap();
        let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(tls.config));
        let listener = TlsListener::new(tcp, acceptor, 2);
        let address = listener.address;
        let mut silent = Vec::new();
        for _ in 0..2 {
            silent.push(TcpStream::connect(address).await.unwrap());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        /// What a read gives within the time, or `None` if it still waits.
        async fn read(stream: &mut TcpStream, ms: u64) -> Option<io::Result<usize>> {
            let mut buffer = [0; 8];
            let read = stream.read(&mut buffer);
            tokio::time::timeout(Duration::from_millis(ms), read)
                .await
                .ok()
        }
        let mut excess = TcpStream::connect(address).await.unwrap();
        let closed = read(&mut excess, 2000).await;
        assert!(matches!(closed, Some(Ok(0) | Err(_))), "closed at once");
        for stream in &mut silent {
            assert!(read(stream, 200).await.is_none(), "still in its handshake");
        }
        // A handshake that is given up makes room for the next one.
        silent.clear();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut next = TcpStream::connect(address).await.unwrap();
        assert!(
            read(&mut next, 300).await.is_none(),
            "taken: in its handshake"
        );
    }

    #[test]
    fn a_certificate_that_is_due_is_renewed_and_one_that_cant_be_is_a_problem() {
        let dir = tempfile::tempdir().unwrap();
        let tls = tls::load_or_make(dir.path(), &["test.local".into()]).unwrap();
        let now = OffsetDateTime::now_utc();
        assert_eq!(renew(&tls.certificate, now), None);
        let due = now + tls::SERVER_LIFETIME - tls::RENEW_BEFORE;
        assert_eq!(renew(&tls.certificate, due), None, "renewed");
        assert!(tls.certificate.not_after() > due + tls::RENEW_BEFORE);

        use std::os::unix::fs::PermissionsExt;
        let set = |mode| {
            let mut permissions = std::fs::metadata(dir.path()).unwrap().permissions();
            permissions.set_mode(mode);
            std::fs::set_permissions(dir.path(), permissions).unwrap();
        };
        set(0o500);
        let later = tls.certificate.not_after() - tls::RENEW_BEFORE;
        let problem = renew(&tls.certificate, later);
        let expired = renew(&tls.certificate, later + tls::SERVER_LIFETIME);
        set(0o700);
        let problem = problem.unwrap();
        assert!(
            problem.starts_with("the network door's certificate expires "),
            "{problem}"
        );
        assert!(problem.contains("can't be renewed"), "{problem}");
        assert!(expired.unwrap().contains("certificate expired "));
    }

    #[tokio::test]
    async fn no_file_is_no_door_and_a_bad_one_is_a_problem() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("page.json");
        let tls = dir.path().join("tls");
        assert!(open(&settings, &tls).await.unwrap().is_none());
        for (text, why) in [
            ("{\"port\": 0}", "must not be 0"),
            ("{\"port\": 70000}", "invalid value"),
            ("{\"port\": 5840, \"host\": \"x\"}", "unknown field"),
            ("[", "EOF"),
        ] {
            std::fs::write(&settings, text).unwrap();
            let error = open(&settings, &tls).await.err().unwrap();
            assert!(
                error.contains("page.json: ") && error.contains(why),
                "{error}"
            );
        }
        assert!(!tls.exists(), "nothing is made for a bad file");
    }
}
