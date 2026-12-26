//! SSH for a session, with a key that it never reads. An ssh agent of the session's own
//! holds the key, outside the sandbox, and only its socket is inside. The hosts are
//! resolved here, `.local` names by Avahi, and only they can be reached on port 22.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::net::Ipv4Addr;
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
use crate::names::Resolve;
use crate::place::{private_dir, unless_missing};

/// The agent's socket, in its directory.
const SOCKET: &str = "socket";

/// How long ssh-keygen may take to look in a file.
const LOOK_LIMIT: Duration = Duration::from_secs(5);

/// Runs an ssh agent beside a command, and ends it with the command, which starts only
/// once the agent has every key. `$0` is the agent's directory, `$1` ssh-agent, `$2`
/// ssh-add and `$3` the number of keys. Ludwig gives the agent the keys from outside,
/// through the socket.
///
/// The agent runs outside the sandbox, as the operator, and whoever has its socket can ask
/// it to load a library (`ssh-add -s` or `-S`). An allowlist that matches no path refuses
/// every one of them.
pub const AGENT: &str = r#"ludwig_socket=$0/socket
ludwig_add=$2
ludwig_keys=$3
"$1" -D -P '!*' -a "$ludwig_socket" </dev/null >/dev/null 2>&1 &
ludwig_agent=$!
shift 3
trap 'kill "$ludwig_agent" 2>/dev/null; wait "$ludwig_agent"' EXIT
ludwig_ready() {
  ludwig_listed=$(SSH_AUTH_SOCK=$ludwig_socket "$ludwig_add" -l 2>/dev/null) || return 1
  ludwig_have=0
  while IFS= read -r ludwig_line; do
    ludwig_have=$((ludwig_have + 1))
  done <<ludwig_end
$ludwig_listed
ludwig_end
  [ "$ludwig_have" -ge "$ludwig_keys" ]
}
ludwig_waited=0
until ludwig_ready; do
  if ! kill -0 "$ludwig_agent" 2>/dev/null; then
    echo "the ssh agent did not start" >&2
    exit 1
  fi
  ludwig_waited=$((ludwig_waited + 1))
  if [ "$ludwig_waited" -gt 1200 ]; then
    echo "the keys for the ssh agent never came" >&2
    exit 1
  fi
  sleep 0.05
done
"$@"
exit $?
"#;

/// One key's public half, and the hosts that ssh offers it to, and no other key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// As `ssh-keygen -y` writes it: the type and the key, without a comment.
    pub public: String,
    pub hosts: Vec<Reached>,
}

/// A host as the session reaches it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reached {
    pub host: SshHost,
    pub address: Ipv4Addr,
}

/// Every host with its address, or the first that has none.
pub fn reach(hosts: &[SshHost], names: &impl Resolve) -> Result<Vec<Reached>, SandboxError> {
    let reached = hosts.iter().map(|host| {
        let address = names
            .resolve(&host.name)
            .map_err(|why| SandboxError::Unresolved {
                name: host.name.clone(),
                why,
            })?;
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

/// The public half of a private key, found here, through a pipe: the private key goes to
/// no file. Without a passphrase, since nobody is there to give one.
pub fn public(key: &Secret, keygen: &Path) -> Result<String, SandboxError> {
    let mut derive = Command::new(keygen);
    derive.args(["-y", "-P", "", "-f", "/dev/stdin"]);
    derive
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY");
    // ssh-keygen's own error says what is wrong with the key, and never the key.
    let derived = call_with(&mut derive, &with_ending(key), LOOK_LIMIT)
        .map_err(|e| SandboxError::BadKey(e.to_string()))?;
    let derived = String::from_utf8_lossy(&derived);
    let mut parts = derived.split_whitespace();
    match (parts.next(), parts.next()) {
        (Some(kind), Some(key)) => Ok(format!("{kind} {key}")),
        _ => Err(SandboxError::BadKey("ssh-keygen gave no public key".into())),
    }
}

/// The key with a line ending, which ssh-add and ssh-keygen need.
fn with_ending(key: &Secret) -> Zeroizing<Vec<u8>> {
    let key = key.bytes();
    let mut input = Zeroizing::new(Vec::with_capacity(key.len() + 1));
    input.extend_from_slice(key);
    if !input.ends_with(b"\n") {
        input.push(b'\n');
    }
    input
}

/// Where the public half of the key with this index is in the session's home.
fn public_file(index: usize) -> String {
    format!("ludwig-key-{}.pub", index + 1)
}

/// For every host: never ask, and give up soon on one that doesn't answer. Nobody reads
/// a session's terminal. In a session's ssh config and in the ssh that git runs.
pub const NEVER_ASK: [(&str, &str); 2] = [("BatchMode", "yes"), ("ConnectTimeout", "10")];

/// [`NEVER_ASK`] as a block of a config.
fn never_ask() -> String {
    let lines = NEVER_ASK.map(|(option, value)| format!("  {option} {value}\n"));
    format!("\nHost *\n{}", lines.concat())
}

/// [`NEVER_ASK`] as the command that git runs for ssh, whatever the config says.
pub fn git_ssh_command() -> String {
    let options = NEVER_ASK.map(|(option, value)| format!(" -o {option}={value}"));
    format!("ssh{}", options.concat())
}

/// The session's `~/.ssh/config`: each host by its name, at the address found here, with
/// only its own key, and [`NEVER_ASK`] for all.
pub fn config(identities: &[Identity]) -> String {
    let mut config = String::from(
        "# Ludwig writes this file each time a session of this repo starts.\n\
         # The keys are in the ssh agent, and the hosts are in repos.json.\n",
    );
    config.push_str(&never_ask());
    for (index, identity) in identities.iter().enumerate() {
        let file = public_file(index);
        for Reached { host, address } in &identity.hosts {
            let SshHost { user, name } = host;
            config.push_str(&format!(
                "\nHost {name}\n  HostName {address}\n  User {user}\n  HostKeyAlias {name}\n  \
                 IdentityFile ~/.ssh/{file}\n  IdentitiesOnly yes\n  AddressFamily inet\n  \
                 StrictHostKeyChecking yes\n  UpdateHostKeys no\n"
            ));
        }
    }
    config
}

/// Put the files in the home's `.ssh`, which must be a directory there: the config, the
/// hosts' keys and the public half of each key.
pub fn write(home: &Path, identities: &[Identity], known_hosts: &str) -> io::Result<()> {
    let dir = home.join(".ssh");
    private_dir(&dir)?;
    for (index, identity) in identities.iter().enumerate() {
        replace(&dir, &public_file(index), &format!("{}\n", identity.public))?;
    }
    replace(&dir, "known_hosts", known_hosts)?;
    replace(&dir, "config", &config(identities))
}

/// The `~/.ssh/config` of a home without one, a session's that has no ssh agent:
/// [`NEVER_ASK`]. What a repo put there is its own, and stays.
pub fn write_unless_there(home: &Path) -> io::Result<()> {
    let dir = home.join(".ssh");
    private_dir(&dir)?;
    let file = dir.join("config");
    if unless_missing(fs::symlink_metadata(&file))?.is_some() {
        return Ok(());
    }
    let text = format!(
        "# Ludwig wrote this file, once: it is the session's to change.\n{}",
        never_ask()
    );
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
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

/// A key for the agent, which signs with it only for its hosts.
#[derive(Debug)]
pub struct AgentKey {
    pub key: Secret,
    pub hosts: Vec<SshHost>,
    /// The operator's file with the hosts' keys, which the agent binds the key to. Never
    /// the session's copy, which it can change.
    pub known_hosts: PathBuf,
}

/// The ssh agent of one session, with the keys that it is to get.
#[derive(Debug)]
pub struct Agent {
    dir: PathBuf,
    ssh_add: PathBuf,
    keys: Vec<AgentKey>,
}

impl Agent {
    /// Ready for a new agent: no socket of an old one is left.
    pub(crate) fn prepare(dir: &Path, ssh_add: &Path, keys: Vec<AgentKey>) -> io::Result<Self> {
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
            keys,
        })
    }

    /// How many keys the agent waits for.
    pub(crate) fn keys(&self) -> usize {
        self.keys.len()
    }

    /// Where the agent's directory is on the host.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// Give the keys to the agent of a command that was started, once it listens. Each
    /// goes through a pipe, and never to a file, and is bound to its hosts' keys: the
    /// agent signs with it only for ssh that is connected to one of them, as the user
    /// listed, and never for anything else.
    pub(crate) fn load(&self, limit: Duration) -> Result<(), SandboxError> {
        let deadline = Instant::now() + limit;
        let socket = self.dir.join(SOCKET);
        while UnixStream::connect(&socket).is_err() {
            if Instant::now() >= deadline {
                return Err(SandboxError::Agent("it did not start".into()));
            }
            thread::sleep(Duration::from_millis(20));
        }
        for AgentKey {
            key,
            hosts,
            known_hosts,
        } in &self.keys
        {
            let mut add = Command::new(&self.ssh_add);
            add.arg("-q").arg("-H").arg(known_hosts);
            for host in hosts {
                add.arg("-h").arg(host.to_string());
            }
            add.arg("-").env("SSH_AUTH_SOCK", &socket);
            add.env("SSH_ASKPASS_REQUIRE", "never")
                .env_remove("DISPLAY")
                .env_remove("WAYLAND_DISPLAY");
            let left = deadline.saturating_duration_since(Instant::now());
            call_with(&mut add, &with_ending(key), left)
                .map_err(|e| SandboxError::Agent(e.to_string()))?;
        }
        Ok(())
    }
}

/// Where the agent's socket is in the sandbox.
pub fn socket_inside(runtime: &Path) -> PathBuf {
    runtime.join("ssh-agent").join(SOCKET)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::Unresolved;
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
            "stage.local" => Ok([192, 168, 1, 5].into()),
            _ => Err(Unresolved::UnknownToAvahi),
        };
        let error = reach(&hosts, &resolve).unwrap_err().to_string();
        assert_eq!(
            error,
            "cannot resolve gone.local, which the session may reach by SSH: \
             Avahi does not know the name"
        );
        let reached = reach(&hosts[..1], &resolve).unwrap();
        assert_eq!(reached, [host("admin@stage.local", [192, 168, 1, 5])]);
        let failing = |_: &str| -> Result<Ipv4Addr, _> { Err(Unresolved::NoAddress) };
        let error = reach(&hosts, &failing).unwrap_err().to_string();
        assert!(error.ends_with("SSH: it has no IPv4 address"), "{error}");
    }

    fn identity(public: &str, hosts: &[Reached]) -> Identity {
        Identity {
            public: public.into(),
            hosts: hosts.to_vec(),
        }
    }

    #[test]
    fn each_host_gets_its_address_its_user_its_own_name_for_the_key_and_one_key() {
        let config = config(&[
            identity(
                "ssh-ed25519 AAAAone",
                &[host("admin@stage.local", [192, 168, 1, 5])],
            ),
            identity(
                "ssh-ed25519 AAAAtwo",
                &[host("admin@prod.local", [192, 168, 1, 6])],
            ),
        ]);
        let entry = |name: &str, address: &str, key: usize| {
            format!(
                "\nHost {name}\n  HostName {address}\n  User admin\n  HostKeyAlias {name}\n  \
                 IdentityFile ~/.ssh/ludwig-key-{key}.pub\n  IdentitiesOnly yes\n  \
                 AddressFamily inet\n  StrictHostKeyChecking yes\n  UpdateHostKeys no\n"
            )
        };
        let entries =
            entry("stage.local", "192.168.1.5", 1) + &entry("prod.local", "192.168.1.6", 2);
        assert!(config.ends_with(&entries), "{config}");
        assert!(config.lines().take(2).all(|line| line.starts_with('#')));
        assert!(
            config.contains("\nHost *\n  BatchMode yes\n  ConnectTimeout 10\n"),
            "{config}"
        );
    }

    /// The real ssh, which reads the config as a session's would, and connects nowhere.
    #[test]
    fn a_home_without_an_ssh_config_gets_one_that_never_asks_and_keeps_its_own() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        write_unless_there(home).unwrap();
        let file = home.join(".ssh/config");
        let mut ssh = Command::new("ssh");
        ssh.arg("-F").arg(&file).args(["-G", "github.com"]);
        let output = without_prompts(&mut ssh)
            .env("HOME", home)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let output = String::from_utf8(output.stdout).unwrap();
        for line in ["batchmode yes", "connecttimeout 10"] {
            assert!(output.lines().any(|l| l == line), "{line}: {output}");
        }
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(&home.join(".ssh")), 0o700);

        fs::write(&file, "Host *\n  User own\n").unwrap();
        write_unless_there(home).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "Host *\n  User own\n");

        let outside = root.path().join("outside");
        fs::write(&outside, "his").unwrap();
        fs::remove_file(&file).unwrap();
        symlink(&outside, &file).unwrap();
        write_unless_there(home).unwrap();
        assert_eq!(
            fs::read_to_string(&outside).unwrap(),
            "his",
            "never followed"
        );
    }

    /// The real ssh, which reads the config as a session's would, and connects nowhere.
    #[test]
    fn ssh_offers_each_host_its_own_key_and_no_other() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        let identities = [
            identity(
                "ssh-ed25519 AAAAone",
                &[host("admin@stage.local", [192, 168, 1, 5])],
            ),
            identity(
                "ssh-ed25519 AAAAtwo",
                &[host("pi@prod.local", [192, 168, 1, 6])],
            ),
        ];
        write(home, &identities, "").unwrap();
        let read = |name: &str| fs::read_to_string(home.join(".ssh").join(name)).unwrap();
        assert_eq!(read("ludwig-key-2.pub"), "ssh-ed25519 AAAAtwo\n");
        let resolved = |name: &str| {
            let mut ssh = Command::new("ssh");
            ssh.arg("-F")
                .arg(home.join(".ssh/config"))
                .args(["-G", name]);
            without_prompts(&mut ssh)
                .env("HOME", home)
                .stdin(std::process::Stdio::null());
            let output = ssh.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            let output = String::from_utf8(output.stdout).unwrap();
            let lines = output.lines().filter(|line| {
                ["identityfile ", "identitiesonly ", "user ", "hostname "]
                    .iter()
                    .any(|key| line.starts_with(key))
            });
            lines.map(str::to_owned).collect::<Vec<_>>()
        };
        let file = |n: usize| format!("identityfile ~/.ssh/ludwig-key-{n}.pub");
        assert_eq!(
            resolved("prod.local"),
            [
                "user pi",
                "hostname 192.168.1.6",
                "identitiesonly yes",
                &file(2)
            ]
        );
        assert_eq!(
            resolved("stage.local"),
            [
                "user admin",
                "hostname 192.168.1.5",
                "identitiesonly yes",
                &file(1)
            ]
        );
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
        symlink(&outside, home.join(".ssh/ludwig-key-1.pub")).unwrap();
        let identities = [identity("ssh-ed25519 AAAA", &[])];
        write(&home, &identities, "keys\n").unwrap();
        assert_eq!(fs::read_to_string(&outside).unwrap(), "his");
        let read = |name: &str| fs::read_to_string(home.join(".ssh").join(name)).unwrap();
        assert_eq!(
            (
                read("config"),
                read("known_hosts"),
                read("ludwig-key-1.pub")
            ),
            (
                config(&identities),
                "keys\n".into(),
                "ssh-ed25519 AAAA\n".into()
            )
        );
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&home.join(".ssh/config")), 0o600);
        assert_eq!(mode(&home.join(".ssh")), 0o700);
        assert_eq!(fs::read_dir(home.join(".ssh")).unwrap().count(), 3);

        fs::remove_dir_all(home.join(".ssh")).unwrap();
        symlink(root.path(), home.join(".ssh")).unwrap();
        assert!(write(&home, &identities, "keys\n").is_err());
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

    /// A key made for a test, and its public half as ssh-keygen wrote it.
    fn made_key(root: &Path, name: &str) -> (Secret, String) {
        let key = root.join(name);
        let mut make = Command::new("ssh-keygen");
        make.args([
            "-q",
            "-t",
            "ed25519",
            "-N",
            "",
            "-C",
            "made-for-a-test",
            "-f",
        ]);
        make.arg(&key).stdin(std::process::Stdio::null());
        assert!(without_prompts(&mut make).status().unwrap().success());
        let private = fs::read(&key).unwrap();
        let without_ending = &private[..private.len() - 1];
        let secret = Secret::new(Zeroizing::new(without_ending.to_vec()));
        (
            secret,
            fs::read_to_string(key.with_extension("pub")).unwrap(),
        )
    }

    #[test]
    fn the_public_half_is_found_without_a_file_or_a_prompt() {
        let root = tempfile::tempdir().unwrap();
        let (key, written) = made_key(root.path(), "key");
        let public = public(&key, Path::new("ssh-keygen")).unwrap();
        assert!(written.starts_with(&format!("{public} ")), "{public}");
        let garbage = Secret::new(Zeroizing::new(b"no key".to_vec()));
        let error = super::public(&garbage, Path::new("ssh-keygen")).unwrap_err();
        let error = error.to_string();
        assert!(
            error.starts_with("cannot find the public half of an ssh key: "),
            "{error}"
        );
        assert!(!error.contains("no key"), "{error}");
    }

    /// What runs beside the real agent: it lists the keys, and then tries each key on each
    /// host, `$1` with the other key and `$2` with its own. A host is an sshd that ssh starts
    /// itself, so nothing listens on a port. `$0` is the test's directory, `$3` sshd.
    const TRIES: &str = r#"ssh-add -L
ludwig_try() {
  ssh -F /dev/null -o BatchMode=yes -o UserKnownHostsFile="$0/known_hosts" \
    -o StrictHostKeyChecking=yes -o IdentitiesOnly=yes -i "$0/$2.pub" \
    -o ProxyCommand="$1 -i -f /dev/null -o HostKey=$0/host-$3 \
    -o AuthorizedKeysFile=$0/authorized_keys -o StrictModes=no -o UsePAM=no \
    -o PidFile=none -o LogLevel=QUIET" "host-$3.test" true </dev/null >/dev/null 2>&1
  echo "$2 on $3: $?"
}
for ludwig_host in a b; do
  for ludwig_key in one two; do
    ludwig_try "$ludwig_sshd" "$ludwig_key" "$ludwig_host"
  done
done
echo hi > "$0/message"
ssh-keygen -Y sign -f "$0/one.pub" -n file "$0/message" </dev/null >/dev/null 2>&1
echo "signed without ssh: $?"
"#;

    /// sshd, which is beside ssh.
    fn sshd() -> PathBuf {
        let path = std::env::var_os("PATH").unwrap();
        let ssh = std::env::split_paths(&path).map(|dir| dir.join("ssh"));
        let ssh = ssh.into_iter().find(|ssh| ssh.exists()).unwrap();
        let sshd = ssh.canonicalize().unwrap().with_file_name("sshd");
        assert!(sshd.exists(), "{}", sshd.display());
        sshd
    }

    /// The real agent, with keys made for the test, and hosts that are sshd started by ssh.
    #[test]
    fn the_agent_gets_every_key_and_signs_with_each_only_for_its_own_host() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let (one, first) = made_key(dir, "one");
        let (two, second) = made_key(dir, "two");
        fs::write(dir.join("authorized_keys"), first.clone() + &second).unwrap();
        let mut known = String::new();
        for host in ["a", "b"] {
            let (_, public) = made_key(dir, &format!("host-{host}"));
            let public = public.split(' ').take(2).collect::<Vec<_>>().join(" ");
            known.push_str(&format!("host-{host}.test {public}\n"));
        }
        // Another host's key, which ssh-add leaves out.
        known.push_str("other.test ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOther\n");
        fs::write(dir.join("known_hosts"), known).unwrap();
        let user = Command::new("id").arg("-un").output().unwrap().stdout;
        let user = String::from_utf8(user).unwrap();
        let key = |key, host: &str| AgentKey {
            key,
            hosts: vec![format!("{}@host-{host}.test", user.trim()).parse().unwrap()],
            known_hosts: dir.join("known_hosts"),
        };
        let keys = vec![key(one, "a"), key(two, "b")];
        let agent = Agent::prepare(&dir.join("agent"), Path::new("ssh-add"), keys).unwrap();
        assert_eq!(agent.keys(), 2);
        let socket = agent.dir().join(SOCKET);
        let mut run = Command::new("/bin/sh");
        run.args(["-c", AGENT])
            .arg(agent.dir())
            .args(["ssh-agent", "ssh-add", "2"]);
        run.args(["/bin/sh", "-c", TRIES]).arg(dir);
        without_prompts(&mut run)
            .env("SSH_AUTH_SOCK", &socket)
            .env("ludwig_sshd", sshd())
            .stdin(std::process::Stdio::null());
        let running = run.stdout(std::process::Stdio::piped()).spawn().unwrap();
        agent.load(Duration::from_secs(10)).unwrap();
        let output = running.wait_with_output().unwrap();
        assert!(output.status.success());
        let output = String::from_utf8(output.stdout).unwrap();
        // The command started once both were there.
        let listed = first + &second;
        let tries = "one on a: 0\ntwo on a: 255\none on b: 255\ntwo on b: 0\n\
                     signed without ssh: 255\n";
        assert_eq!(output, listed + tries);
        assert!(!socket.exists(), "the agent ended with the command");

        let error = agent.load(Duration::ZERO).unwrap_err();
        assert_eq!(
            error.to_string(),
            "cannot give the keys to the ssh agent: it did not start"
        );
    }
}
