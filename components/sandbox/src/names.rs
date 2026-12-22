//! How the names of hosts become addresses. `.local` names are asked of the system's
//! Avahi daemon, over D-Bus: the daemon runs on Nix's glibc, which can't load the
//! system's mDNS module for the normal resolver. Every other name goes to that resolver.

use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::process::Command;
use std::time::Duration;

use program::{Program, call};

/// How long Avahi may take. It gives up on a name by itself after five seconds.
const AVAHI_LIMIT: Duration = Duration::from_secs(10);

/// Finds the one IPv4 address of a host by its name.
pub trait Resolve {
    fn resolve(&self, name: &str) -> Result<Ipv4Addr, Unresolved>;
}

/// In memory, for tests.
impl<F: Fn(&str) -> Result<Ipv4Addr, Unresolved>> Resolve for F {
    fn resolve(&self, name: &str) -> Result<Ipv4Addr, Unresolved> {
        self(name)
    }
}

/// Why a name has no address.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unresolved {
    #[error("Avahi, which resolves .local names, can't be reached: {0}")]
    AvahiUnreachable(String),
    #[error("Avahi does not know the name")]
    UnknownToAvahi,
    #[error("Avahi answered what Ludwig does not understand: {0:?}")]
    AvahiUnclear(String),
    #[error("{0}")]
    Lookup(String),
    #[error("it has no IPv4 address")]
    NoAddress,
}

/// This computer's names: Avahi for `.local`, the normal resolver for the rest.
#[derive(Debug, Clone)]
pub struct Names {
    /// `avahi-resolve-host-name`.
    avahi: Program,
}

impl Names {
    pub fn new(avahi: Program) -> Self {
        Self { avahi }
    }

    fn avahi(&self, name: &str) -> Result<Ipv4Addr, Unresolved> {
        let unreachable = |why: String| Unresolved::AvahiUnreachable(why);
        let program = self.avahi.path().map_err(|e| unreachable(e.to_string()))?;
        let mut ask = Command::new(program);
        ask.arg("-4").arg(name);
        // Not run, failed or no answer in time: either way Avahi said nothing about the name.
        let answer = call(&mut ask, AVAHI_LIMIT).map_err(|e| unreachable(e.to_string()))?;
        avahi_answer(name, &answer)
    }
}

impl Resolve for Names {
    fn resolve(&self, name: &str) -> Result<Ipv4Addr, Unresolved> {
        match is_local(name) {
            true => self.avahi(name),
            false => lookup(name),
        }
    }
}

/// Whether the name is one that mDNS answers for.
fn is_local(name: &str) -> bool {
    let name = name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
    name.ends_with(".local")
}

/// What `avahi-resolve-host-name -4` printed: nothing when it doesn't know the name
/// (it says so on its error output, and succeeds), or one line with the name and its
/// address, separated by a tab.
fn avahi_answer(name: &str, answer: &str) -> Result<Ipv4Addr, Unresolved> {
    let unclear = || Unresolved::AvahiUnclear(answer.to_owned());
    let mut lines = answer.lines();
    let (Some(line), None) = (lines.next(), lines.next()) else {
        return match answer.is_empty() {
            true => Err(Unresolved::UnknownToAvahi),
            false => Err(unclear()),
        };
    };
    let Some((named, address)) = line.split_once('\t') else {
        return Err(unclear());
    };
    if !named.eq_ignore_ascii_case(name) {
        return Err(unclear());
    }
    address.parse().map_err(|_| unclear())
}

/// The first IPv4 address of a name, as the normal resolver finds it.
fn lookup(name: &str) -> Result<Ipv4Addr, Unresolved> {
    let found = (name, 22)
        .to_socket_addrs()
        .map_err(|e| Unresolved::Lookup(e.to_string()))?;
    let mut v4 = found.filter_map(|address| match address {
        SocketAddr::V4(address) => Some(*address.ip()),
        SocketAddr::V6(_) => None,
    });
    v4.next().ok_or(Unresolved::NoAddress)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn avahi_is_understood_only_when_it_names_one_address_for_that_name() {
        let stage = "stage.local";
        let found = avahi_answer(stage, "stage.local\t192.168.0.248\n");
        assert_eq!(found, Ok([192, 168, 0, 248].into()));
        let found = avahi_answer(stage, "Stage.Local\t10.0.0.1\n");
        assert_eq!(found, Ok([10, 0, 0, 1].into()));
        assert_eq!(avahi_answer(stage, ""), Err(Unresolved::UnknownToAvahi));
        let unclear = [
            "\n",
            "stage.local 192.168.0.248\n",
            "other.local\t192.168.0.248\n",
            "stage.local\tfe80::1\n",
            "stage.local\t192.168.0.248 \n",
            "stage.local\t192.168.0.248\nstage.local\t192.168.0.249\n",
        ];
        for answer in unclear {
            let error = avahi_answer(stage, answer);
            assert_eq!(error, Err(Unresolved::AvahiUnclear(answer.into())));
        }
    }

    #[test]
    fn only_local_names_go_to_avahi() {
        let local = ["stage.local", "STAGE.LOCAL", "stage.local.", "a.b.local"];
        assert!(local.into_iter().all(is_local));
        let other = [
            "local",
            "stage.localhost",
            "example.org",
            "127.0.0.1",
            "local.org",
        ];
        assert!(!other.into_iter().any(is_local));
    }

    #[test]
    fn without_avahi_a_local_name_says_so_and_other_names_still_resolve() {
        let names = Names::new(Program::find(
            "avahi-resolve-host-name",
            OsStr::new("/no/such/directory"),
        ));
        let error = names.resolve("stage.local").unwrap_err().to_string();
        assert_eq!(
            error,
            "Avahi, which resolves .local names, can't be reached: \
             avahi-resolve-host-name is not on the PATH of the ludwig daemon"
        );
        assert_eq!(names.resolve("127.0.0.1"), Ok(Ipv4Addr::LOCALHOST));
        assert_eq!(names.resolve("::1"), Err(Unresolved::NoAddress));
    }

    /// The real Avahi and a host on the operator's network: run it by hand, in the devenv
    /// shell, with `cargo test -p sandbox -- --ignored resolves_a_real_local_name`.
    #[test]
    #[ignore = "needs Avahi and mdma-stage2.local on the network"]
    fn resolves_a_real_local_name() {
        let path = std::env::var_os("PATH").unwrap();
        let names = Names::new(Program::find("avahi-resolve-host-name", &path));
        let found = names.resolve("mdma-stage2.local");
        assert_eq!(found, Ok([192, 168, 0, 248].into()));
        let error = names.resolve("no-such-host-for-ludwig.local");
        assert_eq!(error, Err(Unresolved::UnknownToAvahi));
    }
}
