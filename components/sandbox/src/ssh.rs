//! SSH for a session, with a key that it never reads. An ssh agent of the session's own
//! holds the key, outside the sandbox, and only its socket is inside. The hosts are
//! resolved here, where `.local` names work, and only they can be reached on port 22.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use program::{CallError, call, call_with};
use repos::SshHost;
use secrets::Secret;
use zeroize::Zeroizing;

use crate::SandboxError;
use crate::place::{private_dir, unless_missing};

/// The agent's socket, in its directory.
const SOCKET: &str = "socket";

/// How long ssh-keygen may take to look in a file.
const LOOK_LIMIT: Duration = Duration::from_secs(5);

/// Runs an ssh agent beside a command, and ends it with the command, which starts only
/// once the agent has a key. `$0` is the agent's directory, `$1` ssh-agent and `$2`
/// ssh-add. Ludwig gives the agent the key from outside, through the socket.
///
/// The agent runs outside the sandbox, as the operator, and whoever has its socket can ask
/// it to load a library (`ssh-add -s` or `-S`). An allowlist that matches no path refuses
/// every one of them.
pub const AGENT: &str = r#"ludwig_socket=$0/socket
ludwig_add=$2
"$1" -D -P '!*' -a "$ludwig_socket" </dev/null >/dev/null 2>&1 &
ludwig_agent=$!
shift 2
trap 'kill "$ludwig_agent" 2>/dev/null; wait "$ludwig_agent"' EXIT
ludwig_waited=0
until SSH_AUTH_SOCK=$ludwig_socket "$ludwig_add" -l >/dev/null 2>&1; do
  if ! kill -0 "$ludwig_agent" 2>/dev/null; then
    echo "the ssh agent did not start" >&2
    exit 1
  fi
  ludwig_waited=$((ludwig_waited + 1))
  if [ "$ludwig_waited" -gt 1200 ]; then
    echo "the key for the ssh agent never came" >&2
    exit 1
  fi
  sleep 0.05
done
"$@"
exit $?
"#;

/// A host as the session reaches it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reached {
    pub host: SshHost,
    pub address: Ipv4Addr,
}

/// The IPv4 addresses of a name, as this computer resolves it.
pub fn resolve(name: &str) -> io::Result<Vec<Ipv4Addr>> {
    let found = (name, 22).to_socket_addrs()?;
    let v4 = found.filter_map(|address| match address {
        SocketAddr::V4(address) => Some(*address.ip()),
        SocketAddr::V6(_) => None,
    });
    Ok(v4.collect())
}

/// Every host with its address, or the first that has none.
pub fn reach(
    hosts: &[SshHost],
    resolve: impl Fn(&str) -> io::Result<Vec<Ipv4Addr>>,
) -> Result<Vec<Reached>, SandboxError> {
    let reached = hosts.iter().map(|host| {
        let unresolved = |why: String| SandboxError::Unresolved {
            name: host.name.clone(),
            why,
        };
        let addresses = resolve(&host.name).map_err(|e| unresolved(e.to_string()))?;
        let address = addresses.first().copied();
        let address = address.ok_or_else(|| unresolved("it has no IPv4 address".into()))?;
        Ok(Reached {
            host: host.clone(),
            address,
        })
    });
    reached.collect()
}

/// The lines of `file` for the hosts, as `ssh-keygen` finds them, hashed or not. A host
/// that has none is an error: nothing is trusted on first sight.
pub fn known_hosts(hosts: &[Reached], file: &Path, keygen: &Path) -> Result<String, SandboxError> {
    let mut lines = String::new();
    for Reached { host, .. } in hosts {
        let mut look = Command::new(keygen);
        look.arg("-F").arg(&host.name).arg("-f").arg(file);
        let found = match call(&mut look, LOOK_LIMIT) {
            Ok(found) => found,
            Err(CallError::Failed { why, .. }) if why == "exit status: 1" => String::new(),
            Err(e) => return Err(SandboxError::KnownHosts(e.to_string())),
        };
        let keys = found.lines().filter(|line| !line.starts_with('#'));
        let keys: Vec<_> = keys.filter(|line| !line.trim().is_empty()).collect();
        if keys.is_empty() {
            return Err(SandboxError::UnknownHost {
                name: host.name.clone(),
                file: file.to_owned(),
            });
        }
        keys.into_iter().for_each(|key| {
            lines.push_str(key);
            lines.push('\n');
        });
    }
    Ok(lines)
}

/// The session's `~/.ssh/config`: each host by its name, at the address found here.
pub fn config(hosts: &[Reached]) -> String {
    let mut config = String::from(
        "# Ludwig writes this file each time a session of this repo starts.\n\
         # The key is in the ssh agent, and the hosts are in repos.json.\n",
    );
    for Reached { host, address } in hosts {
        let SshHost { user, name } = host;
        config.push_str(&format!(
            "\nHost {name}\n  HostName {address}\n  User {user}\n  HostKeyAlias {name}\n  \
             IdentitiesOnly no\n  AddressFamily inet\n  StrictHostKeyChecking yes\n  \
             UpdateHostKeys no\n"
        ));
    }
    config
}

/// Put both files in the home's `.ssh`, which must be a directory there.
pub fn write(home: &Path, config: &str, known_hosts: &str) -> io::Result<()> {
    let dir = home.join(".ssh");
    private_dir(&dir)?;
    replace(&dir, "known_hosts", known_hosts)?;
    replace(&dir, "config", config)
}

/// Write a new file beside the old and put it in its place, so that what a session left
/// there, such as a link, is replaced and never followed.
fn replace(dir: &Path, name: &str, text: &str) -> io::Result<()> {
    let new = dir.join(format!(".{name}.ludwig"));
    unless_missing(fs::remove_file(&new))?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(new, dir.join(name))
}

/// The ssh agent of one session, with the key that it is to get.
#[derive(Debug)]
pub struct Agent {
    dir: PathBuf,
    ssh_add: PathBuf,
    key: Secret,
}

impl Agent {
    /// Ready for a new agent: no socket of an old one is left.
    pub(crate) fn prepare(dir: &Path, ssh_add: &Path, key: Secret) -> io::Result<Self> {
        let socket = dir.join(SOCKET);
        if socket.as_os_str().len() > 107 {
            let error = format!("{} is too long for a socket", socket.display());
            return Err(io::Error::other(error));
        }
        private_dir(dir)?;
        unless_missing(fs::remove_file(&socket))?;
        Ok(Self {
            dir: dir.to_owned(),
            ssh_add: ssh_add.to_owned(),
            key,
        })
    }

    /// Where the agent's directory is on the host.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// Give the key to the agent of a command that was started, once it listens. The key
    /// goes through a pipe, and never to a file.
    pub(crate) fn load(&self, limit: Duration) -> Result<(), SandboxError> {
        let key = self.key.bytes();
        let deadline = Instant::now() + limit;
        let socket = self.dir.join(SOCKET);
        while UnixStream::connect(&socket).is_err() {
            if Instant::now() >= deadline {
                return Err(SandboxError::Agent("it did not start".into()));
            }
            thread::sleep(Duration::from_millis(20));
        }
        // ssh-add takes no key without a line ending.
        let mut input = Zeroizing::new(Vec::with_capacity(key.len() + 1));
        input.extend_from_slice(key);
        if !input.ends_with(b"\n") {
            input.push(b'\n');
        }
        let mut add = Command::new(&self.ssh_add);
        add.args(["-q", "-"]).env("SSH_AUTH_SOCK", &socket);
        add.env("SSH_ASKPASS_REQUIRE", "never")
            .env_remove("DISPLAY");
        let left = deadline.saturating_duration_since(Instant::now());
        match call_with(&mut add, &input, left) {
            Ok(_) => Ok(()),
            Err(e) => Err(SandboxError::Agent(e.to_string())),
        }
    }
}

/// Where the agent's socket is in the sandbox.
pub fn socket_inside(runtime: &Path) -> PathBuf {
    runtime.join("ssh-agent").join(SOCKET)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn host(host: &str, address: [u8; 4]) -> Reached {
        Reached {
            host: host.parse().unwrap(),
            address: address.into(),
        }
    }

    #[test]
    fn a_name_that_does_not_resolve_is_named() {
        let hosts: Vec<SshHost> = ["admin@stage.local", "pi@gone.local"]
            .iter()
            .map(|h| h.parse().unwrap())
            .collect();
        let resolve = |name: &str| match name {
            "stage.local" => Ok(vec![[192, 168, 1, 5].into(), [10, 0, 0, 1].into()]),
            _ => Ok(vec![]),
        };
        let error = reach(&hosts, resolve).unwrap_err().to_string();
        assert_eq!(
            error,
            "cannot resolve gone.local, which the session may reach by SSH: \
             it has no IPv4 address"
        );
        let reached = reach(&hosts[..1], resolve).unwrap();
        assert_eq!(reached, [host("admin@stage.local", [192, 168, 1, 5])]);
        let failing = |_: &str| Err(io::Error::other("no such host"));
        let error = reach(&hosts, failing).unwrap_err().to_string();
        assert!(error.ends_with("SSH: no such host"), "{error}");
        assert!(resolve_works());
    }

    fn resolve_works() -> bool {
        resolve("127.0.0.1").unwrap() == [Ipv4Addr::LOCALHOST]
    }

    #[test]
    fn each_host_gets_its_address_its_user_and_its_own_name_for_the_key() {
        let config = config(&[host("admin@stage.local", [192, 168, 1, 5])]);
        let entry = "\nHost stage.local\n  HostName 192.168.1.5\n  User admin\n  \
                     HostKeyAlias stage.local\n  IdentitiesOnly no\n  AddressFamily inet\n  \
                     StrictHostKeyChecking yes\n  UpdateHostKeys no\n";
        assert!(config.ends_with(entry), "{config}");
        assert!(config.lines().take(2).all(|line| line.starts_with('#')));
    }

    #[test]
    fn only_the_listed_hosts_keys_are_copied_and_one_missing_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("known_hosts");
        fs::write(
            &file,
            "stage.local ssh-ed25519 AAAAstage\n\
             other.local ssh-ed25519 AAAAother\n\
             kiosk.local,10.0.0.9 ssh-rsa AAAAkiosk\n",
        )
        .unwrap();
        let keygen = Path::new("ssh-keygen");
        let hosts = [
            host("admin@stage.local", [192, 168, 1, 5]),
            host("pi@kiosk.local", [10, 0, 0, 9]),
        ];
        let copied = known_hosts(&hosts, &file, keygen).unwrap();
        let expected = "stage.local ssh-ed25519 AAAAstage\n\
                        kiosk.local,10.0.0.9 ssh-rsa AAAAkiosk\n";
        assert_eq!(copied, expected);

        let missing = [host("admin@new.local", [10, 0, 0, 2])];
        let error = known_hosts(&missing, &file, keygen)
            .unwrap_err()
            .to_string();
        let expected = format!(
            "{} has no key for new.local, and Ludwig never trusts a host on first sight: \
             add its key there",
            file.display()
        );
        assert_eq!(error, expected);
        let nowhere = root.path().join("nowhere");
        let error = known_hosts(&hosts, &nowhere, keygen)
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with("cannot read the hosts' keys: "),
            "{error}"
        );
    }

    #[test]
    fn what_a_session_left_in_its_ssh_directory_is_replaced_and_never_followed() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let outside = root.path().join("outside");
        fs::create_dir_all(home.join(".ssh")).unwrap();
        fs::write(&outside, "his").unwrap();
        symlink(&outside, home.join(".ssh/config")).unwrap();
        symlink(&outside, home.join(".ssh/.known_hosts.ludwig")).unwrap();
        write(&home, "config\n", "keys\n").unwrap();
        assert_eq!(fs::read_to_string(&outside).unwrap(), "his");
        let read = |name: &str| fs::read_to_string(home.join(".ssh").join(name)).unwrap();
        assert_eq!(
            (read("config"), read("known_hosts")),
            ("config\n".into(), "keys\n".into())
        );
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&home.join(".ssh/config")), 0o600);
        assert_eq!(mode(&home.join(".ssh")), 0o700);
        assert_eq!(fs::read_dir(home.join(".ssh")).unwrap().count(), 2);

        fs::remove_dir_all(home.join(".ssh")).unwrap();
        symlink(root.path(), home.join(".ssh")).unwrap();
        assert!(write(&home, "config\n", "keys\n").is_err());
        assert!(!root.path().join("config").exists());
    }

    /// A key on a security key, which the agent keeps with the library that it loads to
    /// sign with. Made by hand: it has no security key behind it.
    const SECURITY_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAASgAAABpzay1zc2
gtZWQyNTUxOUBvcGVuc3NoLmNvbQAAACAAAQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRob
HB0eHwAAAARzc2g6AAAAcAAAAAcAAAAHAAAAGnNrLXNzaC1lZDI1NTE5QG9wZW5zc2guY2
9tAAAAIAABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4fAAAABHNzaDoBAAAABmhh
bmRsZQAAAAAAAAAFcHJvYmUBAgMEBQY=
-----END OPENSSH PRIVATE KEY-----
";

    /// Run with nothing that could ask anybody for anything.
    fn without_prompts(command: &mut Command) -> &mut Command {
        command
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env("SSH_ASKPASS", "/bin/false")
            .env("SSH_ASKPASS_REQUIRE", "never")
    }

    #[test]
    fn the_agent_loads_no_library_that_anybody_asks_for() {
        assert!(AGENT.contains(r#""$1" -D -P '!*' -a "#), "{AGENT}");
        let root = tempfile::tempdir().unwrap();
        let key = root.path().join("security-key");
        fs::write(&key, SECURITY_KEY).unwrap();
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
        // Never loaded: the agent loads the library only to sign.
        let library = root.path().join("library.so");
        fs::write(&library, "").unwrap();
        let socket = root.path().join("socket");
        let adds = |allowed: &str| {
            let mut agent = Command::new("ssh-agent");
            agent.args(["-D", "-P", allowed, "-a"]).arg(&socket);
            let agent = without_prompts(&mut agent)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let mut agent = Killed(agent);
            while UnixStream::connect(&socket).is_err() {
                assert!(agent.0.try_wait().unwrap().is_none(), "the agent ended");
                thread::sleep(Duration::from_millis(20));
            }
            let mut add = Command::new("ssh-add");
            add.arg("-S").arg(&library).arg(&key);
            without_prompts(&mut add).env("SSH_AUTH_SOCK", &socket);
            let added = call(&mut add, Duration::from_secs(10));
            let _ = agent.0.kill();
            let _ = agent.0.wait();
            let _ = fs::remove_file(&socket);
            added.is_ok()
        };
        assert!(adds("*"), "an agent that allows it takes the library");
        let ours = AGENT
            .split("-P '")
            .nth(1)
            .unwrap()
            .split('\'')
            .next()
            .unwrap();
        assert!(!adds(ours), "the session's agent refuses it");
    }

    /// Kills the process when it is dropped, if the test fails before.
    struct Killed(std::process::Child);

    impl Drop for Killed {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// The real agent, with a key made for the test.
    #[test]
    fn the_agent_gets_the_key_through_its_socket_and_ends_with_the_command() {
        let root = tempfile::tempdir().unwrap();
        let key = root.path().join("key");
        let made = Command::new("ssh-keygen")
            .args([
                "-q",
                "-t",
                "ed25519",
                "-N",
                "",
                "-C",
                "made-for-a-test",
                "-f",
            ])
            .arg(&key)
            .status()
            .unwrap();
        assert!(made.success());
        let private = fs::read(&key).unwrap();
        let without_ending = &private[..private.len() - 1];
        let secret = Secret::new(Zeroizing::new(without_ending.to_vec()));
        let agent = Agent::prepare(&root.path().join("agent"), Path::new("ssh-add"), secret);
        let agent = agent.unwrap();
        let socket = agent.dir().join(SOCKET);
        let inside = format!("SSH_AUTH_SOCK={} ssh-add -L", socket.display());
        let mut run = Command::new("/bin/sh");
        run.args(["-c", AGENT])
            .arg(agent.dir())
            .args(["ssh-agent", "ssh-add"]);
        run.args(["/bin/sh", "-c", &inside]);
        let running = run.stdout(std::process::Stdio::piped()).spawn().unwrap();
        agent.load(Duration::from_secs(10)).unwrap();
        let output = running.wait_with_output().unwrap();
        assert!(output.status.success());
        let public = fs::read_to_string(key.with_extension("pub")).unwrap();
        assert_eq!(String::from_utf8(output.stdout).unwrap(), public);
        assert!(!socket.exists(), "the agent ended with the command");

        let error = agent.load(Duration::ZERO).unwrap_err();
        assert_eq!(
            error.to_string(),
            "cannot give the key to the ssh agent: it did not start"
        );
    }
}
