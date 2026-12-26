//! What is in a sandbox, as arguments for bubblewrap. What isn't here isn't there.

use std::ffi::OsString;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use crate::network::Addresses;
use crate::ssh::{self, Agent, Identity, Reached};
use crate::{Places, guard};

/// What programs need from `/etc`: names of users, hosts and services, how to resolve and
/// trust them, the time zone, shared libraries, and Nix's settings. Those missing on this
/// computer are left out.
const ETC: [&str; 15] = [
    "ca-certificates",
    "group",
    "host.conf",
    "hosts",
    "ld.so.cache",
    "localtime",
    "locale.conf",
    "nix/nix.conf",
    "nsswitch.conf",
    "os-release",
    "passwd",
    "protocols",
    "resolv.conf",
    "services",
    "ssl",
];

/// Where the door is in the sandbox. It is mounted as a directory, because the daemon makes
/// a new socket each time it starts.
const DOOR: &str = "/run/ludwig";
const SOCKET: &str = "ludwig.sock";

const NIX_DAEMON: &str = "/nix/var/nix/daemon-socket";

/// The computer and the operator's account, but not their home.
pub struct Host {
    pub uid: u32,
    pub gid: u32,
    pub user: String,
    /// Such as `/bin` to `usr/bin`.
    pub links: Vec<(PathBuf, PathBuf)>,
    pub addresses: Addresses,
}

/// What one repo's session sees beside what they all see. All where they are really.
pub struct Seen {
    pub dir: PathBuf,
    /// `None` if the directory isn't a git repo.
    pub hooks: Option<PathBuf>,
    pub read: Vec<PathBuf>,
    pub ludwig: PathBuf,
    pub places: Places,
    /// What it reaches by SSH, if anything.
    pub keyed: Option<Keyed>,
}

/// A session with an ssh agent.
pub struct Keyed {
    /// Each key with its hosts, in the order of the repo's entry.
    pub identities: Vec<Identity>,
    /// The hosts' lines of the operator's `known_hosts`.
    pub known_hosts: String,
    pub agent: Agent,
}

impl Keyed {
    /// Every key's hosts.
    pub fn hosts(&self) -> impl Iterator<Item = &Reached> {
        self.identities.iter().flat_map(|identity| &identity.hosts)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

impl Seen {
    /// The directories mounted where they are on the host, outer ones first, so that none
    /// covers another. What is in the repo is left out: it is there, and writable.
    pub fn mounts(&self) -> impl Iterator<Item = (&Path, Access)> {
        let given = self.read.iter().chain([&self.ludwig]);
        let given = given.filter(|dir| !dir.starts_with(&self.dir));
        let mut mounts: Vec<_> = given.map(|dir| (&**dir, Access::Read)).collect();
        mounts.push((&self.dir, Access::Write));
        mounts.sort_by_key(|(dir, _)| dir.components().count());
        mounts.into_iter()
    }

    /// The only addresses that it may reach on port 22, those of every key's hosts, if it
    /// has an ssh agent.
    pub fn ssh_addresses(&self) -> Option<Vec<Ipv4Addr>> {
        let keyed = self.keyed.as_ref()?;
        Some(keyed.hosts().map(|reached| reached.address).collect())
    }

    pub fn told(&self) -> String {
        let read: Vec<_> = self.read.iter().map(|d| d.display().to_string()).collect();
        let read = match &read[..] {
            [] => String::new(),
            read => format!(" You can also read {}.", read.join(", ")),
        };
        let ssh = match &self.keyed {
            None => String::new(),
            Some(keyed) => {
                let hosts = keyed.hosts().map(|reached| reached.host.to_string());
                format!(
                    " You can `ssh` to {} through an ssh agent, which has the key: you never \
                     get the key itself. Port 22 is closed to other hosts, but that is only a \
                     speed bump: the limit is where the key is authorised, and you use it only \
                     for what you were asked to do there.",
                    hosts.collect::<Vec<_>>().join(", ")
                )
            }
        };
        format!(
            "You are in a sandbox: of the operator's files you see only this repo, where \
             .git/hooks is read-only.{read}{ssh} Your home directory is this repo's own. The \
             internet and the local network work; other programs and services on this \
             computer can't be reached. If you need more, say what and why with `ludwig \
             ask`; don't try to get around it. A web page that you serve can't be opened in \
             the operator's browser yet: show him pictures or files with `ludwig show`."
        )
    }
}

/// Everything up to the command that runs in the sandbox. `home` is the operator's, where
/// the session's own is mounted, and `devenv` is where that program is.
pub fn arguments(seen: &Seen, host: &Host, home: &Path, devenv: &Path) -> Vec<OsString> {
    let mut args = Args(Vec::new());
    let runtime = PathBuf::from(format!("/run/user/{}", host.uid));
    args.add(["--unshare-user", "--unshare-pid", "--unshare-ipc"]);
    args.add(["--unshare-uts", "--unshare-cgroup-try", "--die-with-parent"]);
    args.add(["--uid", &host.uid.to_string()]);
    args.add(["--gid", &host.gid.to_string()]);
    // Without this it keeps those it got for setting up the network.
    args.add(["--cap-drop", "ALL"]);

    args.bind(Access::Read, "/nix", "/nix");
    // Read-only, so that the session can't put another socket there; it can still connect.
    args.bind(Access::Read, guard::door(&seen.places.guard), NIX_DAEMON);
    args.bind(Access::Read, "/usr", "/usr");
    for (link, to) in &host.links {
        args.add([OsString::from("--symlink"), to.into(), link.into()]);
    }
    for file in ETC {
        let file = Path::new("/etc").join(file);
        args.add([
            OsString::from("--ro-bind-try"),
            file.clone().into(),
            file.into(),
        ]);
    }
    args.add(["--proc", "/proc", "--dev", "/dev"]);
    args.add(["--tmpfs", "/tmp", "--tmpfs", "/var/tmp"]);
    // Writable, because devenv and just put things there.
    args.add(["--perms", "0700", "--tmpfs"]);
    args.add([&runtime]);
    args.bind(Access::Read, &seen.places.door, DOOR);
    let socket = Path::new(DOOR).join(SOCKET);
    args.add([
        OsString::from("--symlink"),
        socket.into(),
        runtime.join(SOCKET).into(),
    ]);
    // The agent's directory, with nothing in it but its socket.
    let agent = seen.keyed.as_ref().map(|keyed| keyed.agent.dir());
    let agent_socket = ssh::socket_inside(&runtime);
    if let (Some(dir), Some(inside)) = (agent, agent_socket.parent()) {
        args.bind(Access::Read, dir, inside);
    }

    args.bind(Access::Write, &seen.places.home, home);
    for (dir, access) in seen.mounts() {
        args.bind(access, dir, dir);
    }
    if let Some(hooks) = &seen.hooks {
        args.bind(Access::Read, hooks, hooks);
    }
    args.add([OsString::from("--chdir"), seen.dir.clone().into()]);

    args.add(["--clearenv"]);
    let bin = devenv.parent().unwrap_or(Path::new("/usr/bin"));
    let mut path = OsString::from(bin);
    path.push(":/usr/bin:");
    path.push(&seen.ludwig);
    args.set("PATH", path);
    args.set("HOME", home);
    args.set("USER", &host.user);
    args.set("LOGNAME", &host.user);
    args.set("SHELL", "/bin/sh");
    args.set("LANG", "C.UTF-8");
    args.set("TERM", "xterm-256color");
    args.set("XDG_RUNTIME_DIR", runtime);
    // Never the store's own files, whatever becomes of the guard.
    args.set("NIX_REMOTE", "daemon");
    // Ludwig's own shell starts a daemon, but not for a session.
    args.set("LUDWIG_STARTING", "1");
    // There is no session bus, and a program that asks for one would start its own, which
    // outlives it: one more each time, for as long as the session runs.
    args.set("DBUS_SESSION_BUS_ADDRESS", NO_BUS);
    // Nobody reads the session's terminal, so git and ssh that would ask there fail at
    // once: they never wait.
    for (name, value) in NEVER_ASK {
        args.set(name, value);
    }
    args.set("GIT_SSH_COMMAND", ssh::git_ssh_command());
    args.set("GIT_CONFIG_COUNT", NO_FETCH.len().to_string());
    for (index, key) in NO_FETCH.iter().enumerate() {
        args.set(&format!("GIT_CONFIG_KEY_{index}"), *key);
        args.set(&format!("GIT_CONFIG_VALUE_{index}"), "false");
    }
    if agent.is_some() {
        args.set("SSH_AUTH_SOCK", agent_socket);
    }
    args.add(["--"]);
    args.0
}

/// A session bus address that libdbus and GIO take as "there is none", so that neither
/// autolaunches a `dbus-daemon`.
pub const NO_BUS: &str = "disabled:";

/// What keeps git and ssh from asking for a password, a passphrase or a host key, beside
/// `GIT_SSH_COMMAND`, which has [`ssh::NEVER_ASK`].
pub const NEVER_ASK: [(&str, &str); 3] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("SSH_ASKPASS", "/bin/false"),
    ("SSH_ASKPASS_REQUIRE", "never"),
];

/// git flow's settings for fetching from origin before it starts or finishes a branch,
/// each set to false: a session never fetches.
pub const NO_FETCH: [&str; 6] = [
    "gitflow.feature.start.fetch",
    "gitflow.feature.finish.fetch",
    "gitflow.release.start.fetch",
    "gitflow.release.finish.fetch",
    "gitflow.hotfix.start.fetch",
    "gitflow.hotfix.finish.fetch",
];

/// What an errand works on: files that Ludwig wrote for it, and the directory where what
/// lasts from one of its runs to the next is kept, if anything does.
#[derive(Debug, Clone, Copy)]
pub struct Work<'a> {
    pub dir: &'a Path,
    /// Where it is really: at [`ERRAND_STATE`] in the box.
    pub state: Option<&'a Path>,
}

/// Where an errand's state is, writable, outside its read-only files: `$TOFU_STATE`.
pub const ERRAND_STATE: &str = "/state";

/// An errand's home and working directory, both empty, in memory, and gone with it.
pub const ERRAND_HOME: &str = "/home/errand";
const ERRAND_WORK: &str = "/work";

/// What the shell between pasta and bubblewrap, and bubblewrap itself, put in the
/// environment of their own accord. bubblewrap sets `PWD` after its last option, so `env`
/// takes them out, as the last step before the program.
const NOT_GIVEN: [&str; 4] = ["PWD", "OLDPWD", "SHLVL", "_"];

/// Everything up to the program of an errand: one run of a command with a secret, outside
/// every session's sandbox and without the operator's files. It sees the store and the
/// system's programs, read-only, what [`ETC`] names, and an empty home and working
/// directory: no repo, nothing of the operator's home, no Nix daemon, runtime directory,
/// D-Bus or ssh agent.
///
/// With `work`, its working directory is that, read-only, and its state is writable at
/// [`ERRAND_STATE`].
///
/// The environment isn't here, so that no value is in an argument, where every process on
/// the computer could read it: the box passes on its own, but for [`NOT_GIVEN`].
pub fn errand_arguments(host: &Host, work: Option<&Work>) -> Vec<OsString> {
    let mut args = Args(Vec::new());
    args.add(["--unshare-user", "--unshare-pid", "--unshare-ipc"]);
    args.add(["--unshare-uts", "--unshare-cgroup-try", "--die-with-parent"]);
    // No terminal to type into, should it get one.
    args.add(["--new-session"]);
    args.add(["--uid", &host.uid.to_string()]);
    args.add(["--gid", &host.gid.to_string()]);
    args.add(["--cap-drop", "ALL"]);
    for dir in program::FIXED {
        args.bind(Access::Read, dir, dir);
    }
    for (link, to) in &host.links {
        args.add([OsString::from("--symlink"), to.into(), link.into()]);
    }
    for file in ETC {
        let file = Path::new("/etc").join(file);
        args.add([
            OsString::from("--ro-bind-try"),
            file.clone().into(),
            file.into(),
        ]);
    }
    args.add(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
    args.add(["--perms", "0700", "--tmpfs", ERRAND_HOME]);
    args.add(["--perms", "0700", "--tmpfs", ERRAND_WORK]);
    if let Some(work) = work {
        args.bind(Access::Read, work.dir, ERRAND_WORK);
        if let Some(kept) = work.state {
            args.bind(Access::Write, kept, ERRAND_STATE);
        }
    }
    args.add(["--chdir", ERRAND_WORK]);
    args.add(["--", "/usr/bin/env"]);
    for name in NOT_GIVEN {
        args.add(["-u", name]);
    }
    args.0
}

/// Where a repo's `.git` is in the box that git reads it in.
pub const GIT_DIR: &str = "/repo.git";

/// Everything up to git, in a box of its own that reads a repo's `.git`: the store and
/// the system's programs, the `.git` read-only, and nothing else. No network, no home, no
/// runtime directory: a git that obeys settings that a session wrote runs nothing that
/// reaches out of it.
pub fn git_arguments(host: &Host, git_dir: &Path) -> Vec<OsString> {
    let mut args = Args(Vec::new());
    args.add(["--unshare-all", "--die-with-parent", "--new-session"]);
    args.add(["--cap-drop", "ALL"]);
    for dir in program::FIXED {
        args.bind(Access::Read, dir, dir);
    }
    for (link, to) in &host.links {
        args.add([OsString::from("--symlink"), to.into(), link.into()]);
    }
    args.add(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
    args.bind(Access::Read, git_dir, GIT_DIR);
    args.add(["--chdir", "/", "--"]);
    args.0
}

struct Args(Vec<OsString>);

impl Args {
    fn add<S: Into<OsString>, const N: usize>(&mut self, args: [S; N]) {
        self.0.extend(args.map(Into::into));
    }

    fn bind(&mut self, access: Access, from: impl Into<OsString>, to: impl Into<OsString>) {
        let how = match access {
            Access::Read => "--ro-bind",
            Access::Write => "--bind",
        };
        self.add([how.into(), from.into(), to.into()]);
    }

    fn set(&mut self, name: &str, value: impl Into<OsString>) {
        self.add(["--setenv".into(), name.into(), value.into()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> secrets::Secret {
        secrets::Secret::new(zeroize::Zeroizing::new(b"key".to_vec()))
    }

    fn seen(read: &[&str]) -> Seen {
        Seen {
            dir: "/home/n/projects/utsikt".into(),
            hooks: Some("/home/n/projects/utsikt/.git/hooks".into()),
            read: read.iter().map(PathBuf::from).collect(),
            ludwig: "/home/n/projects/ludwig/target/debug".into(),
            places: Places {
                home: "/data/homes/utsikt".into(),
                door: "/run/user/7/ludwig-1/doors/utsikt".into(),
                guard: "/run/user/7/ludwig-1/guards/utsikt".into(),
                agent: "/run/user/7/ludwig-1/agents/utsikt".into(),
            },
            keyed: None,
        }
    }

    fn args(seen: &Seen) -> Vec<String> {
        let host = Host {
            uid: 7,
            gid: 8,
            user: "n".into(),
            links: vec![("/bin".into(), "usr/bin".into())],
            addresses: Addresses::default(),
        };
        let devenv = Path::new("/nix/store/x/bin/devenv");
        let args = arguments(seen, &host, Path::new("/home/n"), devenv);
        args.into_iter().map(|a| a.into_string().unwrap()).collect()
    }

    /// Every mount of something on the host, in order.
    fn mounted(args: &[String]) -> Vec<(&str, &str, &str)> {
        let binds = args.windows(3).filter(|a| a[0].contains("bind"));
        binds.map(|a| (&*a[0], &*a[1], &*a[2])).collect()
    }

    #[test]
    fn only_what_a_session_needs_is_mounted() {
        let args = args(&seen(&["/home/n/projects/mdma"]));
        let (etc, rest): (Vec<_>, Vec<_>) = mounted(&args)
            .into_iter()
            .partition(|(_, from, _)| from.starts_with("/etc/"));
        assert!(
            etc.iter()
                .all(|(how, from, to)| *how == "--ro-bind-try" && from == to)
        );
        assert_eq!(etc.len(), ETC.len());
        let guard = "/run/user/7/ludwig-1/guards/utsikt/door";
        let (repo, ludwig) = (
            "/home/n/projects/utsikt",
            "/home/n/projects/ludwig/target/debug",
        );
        let hooks = "/home/n/projects/utsikt/.git/hooks";
        let mdma = "/home/n/projects/mdma";
        let expected = [
            ("--ro-bind", "/nix", "/nix"),
            ("--ro-bind", guard, "/nix/var/nix/daemon-socket"),
            ("--ro-bind", "/usr", "/usr"),
            (
                "--ro-bind",
                "/run/user/7/ludwig-1/doors/utsikt",
                "/run/ludwig",
            ),
            ("--bind", "/data/homes/utsikt", "/home/n"),
            ("--ro-bind", mdma, mdma),
            ("--bind", repo, repo),
            ("--ro-bind", ludwig, ludwig),
            ("--ro-bind", hooks, hooks),
        ];
        assert_eq!(rest, expected);
    }

    #[test]
    fn a_wider_directory_never_covers_the_repo() {
        let mut seen = seen(&["/home/n/projects", "/home/n/projects/utsikt/docs"]);
        let mounts = |seen: &Seen| -> Vec<(PathBuf, Access)> {
            seen.mounts()
                .map(|(dir, access)| (dir.to_owned(), access))
                .collect()
        };
        let projects = (PathBuf::from("/home/n/projects"), Access::Read);
        let repo = (PathBuf::from("/home/n/projects/utsikt"), Access::Write);
        let found = mounts(&seen);
        assert_eq!(found[..2], [projects.clone(), repo.clone()]);
        assert_eq!(found.len(), 3, "what is in the repo stays writable");
        seen.ludwig = "/home/n/projects/utsikt/target/debug".into();
        assert_eq!(
            mounts(&seen),
            [projects, repo],
            "so that Ludwig can build itself"
        );
    }

    #[test]
    fn the_environment_starts_empty() {
        let args = args(&seen(&[]));
        let set = args.iter().enumerate().filter(|(_, a)| *a == "--setenv");
        let names: Vec<_> = set.map(|(i, _)| &*args[i + 1]).collect();
        let expected = [
            "PATH",
            "HOME",
            "USER",
            "LOGNAME",
            "SHELL",
            "LANG",
            "TERM",
            "XDG_RUNTIME_DIR",
            "NIX_REMOTE",
            "LUDWIG_STARTING",
            "DBUS_SESSION_BUS_ADDRESS",
            "GIT_TERMINAL_PROMPT",
            "SSH_ASKPASS",
            "SSH_ASKPASS_REQUIRE",
            "GIT_SSH_COMMAND",
            "GIT_CONFIG_COUNT",
        ];
        let configs = (0..NO_FETCH.len()).flat_map(|n| {
            [
                format!("GIT_CONFIG_KEY_{n}"),
                format!("GIT_CONFIG_VALUE_{n}"),
            ]
        });
        let expected: Vec<String> = expected
            .into_iter()
            .map(String::from)
            .chain(configs)
            .collect();
        assert_eq!(names, expected);
        let cleared = args.iter().position(|a| a == "--clearenv").unwrap();
        assert!(cleared < args.iter().position(|a| a == "--setenv").unwrap());
        assert_eq!(args.last().unwrap(), "--");
        assert!(args.windows(2).any(|a| a == ["--cap-drop", "ALL"]));
    }

    #[test]
    fn nothing_in_a_session_starts_a_session_bus() {
        let args = args(&seen(&[]));
        let no_bus = ["--setenv", "DBUS_SESSION_BUS_ADDRESS", "disabled:"];
        assert!(args.windows(3).any(|a| a == no_bus), "{args:?}");
    }

    /// For every session, also one with an ssh agent: only the prompts go.
    #[test]
    fn git_and_ssh_in_a_session_never_ask_and_never_fetch() {
        let plain = seen(&[]);
        let mut keyed = seen(&[]);
        let root = tempfile::tempdir().unwrap();
        let keys = vec![ssh::AgentKey {
            key: key(),
            hosts: vec!["admin@stage.local".parse().unwrap()],
            known_hosts: "/k".into(),
        }];
        keyed.keyed = Some(Keyed {
            identities: vec![],
            known_hosts: String::new(),
            agent: Agent::prepare(root.path(), Path::new("/usr/bin/ssh-add"), keys).unwrap(),
        });
        for seen in [plain, keyed] {
            let args = args(&seen);
            let set = |name: &str, value: &str| {
                let set = ["--setenv", name, value];
                assert!(
                    args.windows(3).any(|a| a == set),
                    "{name}={value}: {args:?}"
                );
            };
            set("GIT_TERMINAL_PROMPT", "0");
            set("SSH_ASKPASS", "/bin/false");
            set("SSH_ASKPASS_REQUIRE", "never");
            set(
                "GIT_SSH_COMMAND",
                "ssh -o BatchMode=yes -o ConnectTimeout=10",
            );
            set("GIT_CONFIG_COUNT", &NO_FETCH.len().to_string());
            let mut configs = Vec::new();
            for n in 0..NO_FETCH.len() {
                let value = |name: String| {
                    let at = args.iter().position(|a| *a == name).unwrap();
                    args[at + 1].clone()
                };
                let pair = (
                    value(format!("GIT_CONFIG_KEY_{n}")),
                    value(format!("GIT_CONFIG_VALUE_{n}")),
                );
                configs.push(pair);
            }
            let mut fetches: Vec<_> = configs
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect();
            fetches.sort();
            let mut expected: Vec<_> = ["feature", "hotfix", "release"]
                .iter()
                .flat_map(|kind| {
                    ["finish", "start"].map(|when| format!("gitflow.{kind}.{when}.fetch=false"))
                })
                .collect();
            expected.sort();
            assert_eq!(fetches, expected);
        }
    }

    #[test]
    fn the_door_is_where_the_command_line_looks() {
        let args = args(&seen(&[]));
        let link = [
            "--symlink",
            "/run/ludwig/ludwig.sock",
            "/run/user/7/ludwig.sock",
        ];
        assert!(args.windows(3).any(|a| a == link));
        let runtime = ["--setenv", "XDG_RUNTIME_DIR", "/run/user/7"];
        assert!(args.windows(3).any(|a| a == runtime));
    }

    #[test]
    fn a_session_with_an_ssh_agent_gets_its_socket_and_nothing_else_of_it() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("agents/utsikt");
        let mut seen = seen(&[]);
        let identity = |host: &str, address: [u8; 4]| Identity {
            public: "ssh-ed25519 AAAA".into(),
            hosts: vec![Reached {
                host: host.parse().unwrap(),
                address: address.into(),
            }],
        };
        let keys = ["admin@stage.local", "admin@prod.local"].map(|host| ssh::AgentKey {
            key: key(),
            hosts: vec![host.parse().unwrap()],
            known_hosts: "/k".into(),
        });
        let keys = keys.into();
        seen.keyed = Some(Keyed {
            identities: vec![
                identity("admin@stage.local", [192, 168, 1, 5]),
                identity("admin@prod.local", [192, 168, 1, 6]),
            ],
            known_hosts: String::new(),
            agent: Agent::prepare(&dir, Path::new("/usr/bin/ssh-add"), keys).unwrap(),
        });
        let args = args(&seen);
        let dir = dir.to_str().unwrap();
        let mount = ["--ro-bind", dir, "/run/user/7/ssh-agent"];
        assert!(args.windows(3).any(|a| a == mount), "{args:?}");
        let socket = ["--setenv", "SSH_AUTH_SOCK", "/run/user/7/ssh-agent/socket"];
        assert!(args.windows(3).any(|a| a == socket));
        let tmpfs = args.iter().position(|a| a == "/run/user/7").unwrap();
        let bound = args
            .iter()
            .position(|a| a == "/run/user/7/ssh-agent")
            .unwrap();
        assert!(tmpfs < bound, "the runtime directory doesn't cover it");
        assert_eq!(
            seen.ssh_addresses(),
            Some(vec![
                Ipv4Addr::new(192, 168, 1, 5),
                Ipv4Addr::new(192, 168, 1, 6)
            ])
        );
        let told = seen.told();
        assert!(
            told.contains("`ssh` to admin@stage.local, admin@prod.local through an ssh agent"),
            "{told}"
        );
        assert!(
            told.contains("only a speed bump: the limit is where the key is authorised"),
            "{told}"
        );

        // Without the agent's mount and socket, the same as a session without an agent.
        let plain = self::args(&self::seen(&[]));
        let mut without = Vec::new();
        let mut rest = &args[..];
        while let [first, ..] = rest {
            let three = rest.get(..3).unwrap_or(rest);
            if three == mount || three == socket {
                rest = &rest[3..];
            } else {
                without.push(first.clone());
                rest = &rest[1..];
            }
        }
        assert_eq!(without, plain);
        // Nothing of ssh, but the settings that keep it from asking.
        let mut never_ask: Vec<_> = NEVER_ASK.iter().flat_map(|(n, v)| [*n, *v]).collect();
        let command = ssh::git_ssh_command();
        never_ask.extend(["GIT_SSH_COMMAND", &command]);
        assert!(
            !plain
                .iter()
                .filter(|a| !never_ask.contains(&a.as_str()))
                .any(|a| a.contains("ssh") || a.contains("SSH"))
        );
        assert_eq!(self::seen(&[]).ssh_addresses(), None);
    }

    #[test]
    fn a_session_is_told_what_it_sees() {
        let told = seen(&["/srv/a", "/srv/b"]).told();
        for part in ["read /srv/a, /srv/b.", "`ludwig ask`", "browser yet"] {
            assert!(told.contains(part), "{part}");
        }
        assert!(!seen(&[]).told().contains("also read"));
    }

    #[test]
    fn git_reads_a_repo_in_a_box_without_a_network_or_a_home() {
        let host = Host {
            uid: 7,
            gid: 8,
            user: "n".into(),
            links: vec![],
            addresses: Addresses::default(),
        };
        let args: Vec<String> = git_arguments(&host, Path::new("/projects/mdma/.git"))
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        assert_eq!(
            mounted(&args),
            [
                ("--ro-bind", "/nix/store", "/nix/store"),
                ("--ro-bind", "/usr", "/usr"),
                ("--ro-bind", "/projects/mdma/.git", "/repo.git"),
            ]
        );
        assert!(
            args.iter().any(|a| a == "--unshare-all"),
            "no network either"
        );
        assert_eq!(args.last().unwrap(), "--");
    }

    #[test]
    fn an_errand_sees_the_store_and_nothing_of_the_operator() {
        let host = Host {
            uid: 7,
            gid: 8,
            user: "n".into(),
            links: vec![("/bin".into(), "usr/bin".into())],
            addresses: Addresses::default(),
        };
        let args: Vec<String> = errand_arguments(&host, None)
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        let (etc, rest): (Vec<_>, Vec<_>) = mounted(&args)
            .into_iter()
            .partition(|(_, from, _)| from.starts_with("/etc/"));
        assert_eq!(etc.len(), ETC.len());
        assert!(
            etc.iter()
                .all(|(how, from, to)| *how == "--ro-bind-try" && from == to)
        );
        let expected = [
            ("--ro-bind", "/nix/store", "/nix/store"),
            ("--ro-bind", "/usr", "/usr"),
        ];
        assert_eq!(
            rest, expected,
            "no daemon socket, home, repo or runtime directory"
        );
        for empty in [ERRAND_HOME, "/work", "/tmp"] {
            let at = args.iter().position(|a| a == empty).unwrap();
            assert_eq!(args[at - 1], "--tmpfs", "{empty}");
        }
        assert!(args.windows(2).any(|a| a == ["--chdir", "/work"]));
        for flag in [
            "--unshare-user",
            "--unshare-pid",
            "--die-with-parent",
            "--new-session",
        ] {
            assert!(args.iter().any(|a| a == flag), "{flag}");
        }
        assert!(args.windows(2).any(|a| a == ["--cap-drop", "ALL"]));
        assert!(!args.iter().any(|a| a == "--setenv" || a == "--clearenv"));
        assert!(
            !args
                .iter()
                .any(|a| a.contains("/run") || a.contains("/home/n"))
        );
        let program = args.iter().position(|a| a == "--").unwrap();
        let unset = ["-u", "PWD", "-u", "OLDPWD", "-u", "SHLVL", "-u", "_"];
        assert_eq!(
            args[program + 1..],
            [&["/usr/bin/env"][..], &unset].concat()
        );

        let work = Work {
            dir: Path::new("/tmp/ludwig-export-1"),
            state: Some(Path::new("/data/state/presemble")),
        };
        let args: Vec<String> = errand_arguments(&host, Some(&work))
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        let rest: Vec<_> = mounted(&args)
            .into_iter()
            .filter(|(_, from, _)| !from.starts_with("/etc/"))
            .collect();
        assert_eq!(
            rest[2..],
            [
                ("--ro-bind", "/tmp/ludwig-export-1", "/work"),
                ("--bind", "/data/state/presemble", "/state"),
            ],
            "the export over the empty one, and the state beside it"
        );
        let tmpfs = args.iter().position(|a| a == "/work").unwrap();
        let export = args
            .iter()
            .position(|a| a == "/tmp/ludwig-export-1")
            .unwrap();
        assert!(tmpfs < export);
    }
}
