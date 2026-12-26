//! What a session that Ludwig starts can see and reach: its repo, a home of its own, the
//! tools of its devenv, what the operator's list gives it, and the network outside this
//! computer.
//!
//! Around the session is bubblewrap, for what it sees; around that pasta, for a network of
//! its own; and beside them the guard in front of the Nix daemon. [`Sandboxes`] looks at the
//! host and prepares the places, and [`arguments`](bubble::arguments) decides what is mounted.

mod bubble;
mod guard;
mod names;
mod network;
mod place;
mod ssh;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use program::{CallError, Missing, Program, call};
use repos::{Private, PrivateError, Repo};
use secrets::Secret;

pub use bubble::{ERRAND_STATE, Work};
use bubble::{Host, Keyed, Seen};
use names::Names;
pub use names::Unresolved;
use network::Addresses;
use place::{private_dir, real_dir, real_dirs, unless_missing};

/// How long the sandbox may take to be tried out before a session starts in it.
const TRY_LIMIT: Duration = Duration::from_secs(30);

/// Runs in pasta's network, where it may still change that: closes it and then runs its
/// arguments. `$1` is nft and `$2` the filter.
const CLOSED: &str = r#"printf '%s' "$2" | "$1" -f - || exit 1
shift 2
"$@"
exit $?
"#;

/// The programs that set up a sandbox, and the one that enters a repo's tools in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tools {
    pasta: Program,
    nft: Program,
    bwrap: Program,
    socat: Program,
    nix: Program,
    devenv: Program,
    /// Only for a session with an ssh agent.
    ssh_agent: Program,
    ssh_add: Program,
    ssh_keygen: Program,
    /// Only for a session that reaches a `.local` host.
    avahi_resolve: Program,
}

impl Tools {
    /// `path` is the daemon's `PATH`.
    pub fn find(path: &OsStr) -> Self {
        let find = |name| Program::find(name, path);
        Self {
            pasta: find("pasta"),
            nft: find("nft"),
            bwrap: find("bwrap"),
            socat: find("socat"),
            nix: find("nix"),
            devenv: find("devenv"),
            ssh_agent: find("ssh-agent"),
            ssh_add: find("ssh-add"),
            ssh_keygen: find("ssh-keygen"),
            avahi_resolve: find("avahi-resolve-host-name"),
        }
    }

    /// What every session needs.
    pub fn missing(&self) -> Option<Missing> {
        let Self {
            pasta,
            nft,
            bwrap,
            socat,
            nix,
            devenv,
            ..
        } = self;
        let all = [pasta, nft, bwrap, socat, nix, devenv];
        all.into_iter().find_map(|program| program.path().err())
    }

    /// What an errand needs.
    fn missing_for_errand(&self) -> Option<Missing> {
        let all = [&self.pasta, &self.nft, &self.bwrap];
        all.into_iter().find_map(|program| program.path().err())
    }

    /// What a session with an ssh agent needs as well.
    fn missing_for_ssh(&self) -> Option<Missing> {
        let all = [&self.ssh_agent, &self.ssh_add, &self.ssh_keygen];
        all.into_iter().find_map(|program| program.path().err())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SandboxError {
    #[error(transparent)]
    Missing(#[from] Missing),
    #[error(transparent)]
    Private(#[from] PrivateError),
    #[error("the ludwig daemon has no HOME, and a session's home is put in its place")]
    NoHome,
    #[error("cannot prepare the sandbox: {0}")]
    Prepare(#[from] io::Error),
    #[error("{} is no directory: a session needs the repo's main checkout", .0.display())]
    NoMainCheckout(PathBuf),
    #[error("{name} is {}, which can't be seen from a sandbox", .path.display())]
    Hidden { name: &'static str, path: PathBuf },
    #[error("the sandbox does not start: {0}")]
    Broken(CallError),
    #[error("cannot resolve {name}, which the session may reach by SSH: {why}")]
    Unresolved { name: String, why: Unresolved },
    #[error(
        "{} has no key for {name}, and Ludwig never trusts a host on first sight: add its \
         key there",
        .file.display()
    )]
    UnknownHost { name: String, file: PathBuf },
    #[error("cannot read the hosts' keys: {0}")]
    KnownHosts(String),
    #[error("cannot give the keys to the ssh agent: {0}")]
    Agent(String),
    #[error("the session may use {wanted} ssh keys, but {given} were given")]
    Keys { wanted: usize, given: usize },
    #[error("cannot find the public half of an ssh key: {0}")]
    BadKey(String),
    #[error("ssh keys {first} and {again} in repos.json are the same key")]
    SameKey { first: usize, again: usize },
    #[error(
        "{} is not in {}, which is all that an errand sees",
        .0.display(),
        program::FIXED.join(" or ")
    )]
    Unseen(PathBuf),
    #[error("{} has a '=' in its name, which env would take for a variable", .0.display())]
    Equals(PathBuf),
    #[error("{} has a ':' in its name, which a PATH can't have", .0.display())]
    Colon(PathBuf),
}

/// The places of one repo, which nothing else uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// The home of its sessions, which lasts.
    pub home: PathBuf,
    /// Where the socket is through which its sessions reach Ludwig.
    pub door: PathBuf,
    /// For the guard in front of the Nix daemon.
    pub guard: PathBuf,
    /// For the session's ssh agent, if it gets one.
    pub agent: PathBuf,
}

/// Makes the sandboxes of one Ludwig.
pub struct Sandboxes {
    tools: Tools,
    private: Private,
    /// The operator's home. A session's own is mounted in its place.
    home: Option<PathBuf>,
    /// The directory of the `ludwig` program, and not the program: a rebuild replaces that.
    ludwig: PathBuf,
}

impl Sandboxes {
    pub fn new(tools: Tools, private: Private, home: Option<PathBuf>, ludwig: PathBuf) -> Self {
        Self {
            tools,
            private,
            home,
            ludwig,
        }
    }

    pub fn tools(&self) -> &Tools {
        &self.tools
    }

    /// Everything that a sandbox for the repo needs, tried out. An error means that no
    /// session may start. A repo that may use SSH comes with its keys, in the order of its
    /// entry, which the sandbox's agent gets once the session runs; any other without.
    pub fn prepare(
        &self,
        repo: &Repo,
        places: Places,
        keys: Vec<Secret>,
    ) -> Result<Sandbox, SandboxError> {
        let (wanted, given) = (repo.ssh.len(), keys.len());
        if wanted != given {
            return Err(SandboxError::Keys { wanted, given });
        }
        if let Some(missing) = self.tools.missing() {
            return Err(missing.into());
        }
        let home = self.home.as_deref().ok_or(SandboxError::NoHome)?;
        let dir = self.private.resolve(&repo.dir)?;
        let read = repo.read.iter().map(|dir| self.private.resolve(dir));
        let read = read.collect::<Result<Vec<_>, _>>()?;
        let keyed = (!keys.is_empty()).then(|| self.keyed(&repo.ssh, &places, keys));
        let keyed = keyed.transpose()?;
        let seen = Seen {
            hooks: hooks(&dir)?,
            dir,
            read,
            ludwig: self.ludwig.canonicalize()?,
            places,
            keyed,
        };
        private_dir(&seen.places.home)?;
        private_dir(&seen.places.door)?;
        guard::prepare(&seen.places.guard, self.tools.nix.path()?)?;
        for mounted in seen.mounts().map(|(dir, _)| dir) {
            if let Ok(below) = mounted.strip_prefix(home) {
                real_dirs(&seen.places.home, below)?;
            }
        }
        introduce(&seen.places.home, git_identity)?;
        match &seen.keyed {
            Some(keyed) => ssh::write(&seen.places.home, &keyed.identities, &keyed.known_hosts)?,
            None => ssh::write_unless_there(&seen.places.home)?,
        }

        let agent = self.agent(&seen)?;
        let around = self.around(&seen, &host()?, home)?;
        let told = seen.told();
        let sandbox = Sandbox {
            agent: seen.keyed.map(|keyed| keyed.agent).zip(agent),
            around,
            devenv: visible("devenv", self.tools.devenv.path()?)?,
            told,
        };
        // Without the agent, which would wait for a key.
        let version = [sandbox.devenv(), OsStr::new("version")];
        let tried = sandbox.without_agent(version);
        let [first, rest @ ..] = &tried[..] else {
            unreachable!("a command has a program");
        };
        call(Command::new(first).args(rest), TRY_LIMIT).map_err(SandboxError::Broken)?;
        Ok(sandbox)
    }

    /// The hosts, their keys and the public half of each of the session's keys, found
    /// before anything is written.
    fn keyed(
        &self,
        ssh: &[repos::Ssh],
        places: &Places,
        keys: Vec<Secret>,
    ) -> Result<Keyed, SandboxError> {
        if let Some(missing) = self.tools.missing_for_ssh() {
            return Err(missing.into());
        }
        let names = Names::new(self.tools.avahi_resolve.clone());
        let keygen = self.tools.ssh_keygen.path()?;
        let mut identities: Vec<ssh::Identity> = Vec::new();
        let mut known_hosts = String::new();
        for (entry, key) in ssh.iter().zip(&keys) {
            let public = ssh::public(key, keygen)?;
            // The agent holds one of each, and would wait for the other.
            if let Some(first) = identities.iter().position(|had| had.public == public) {
                let (first, again) = (first + 1, identities.len() + 1);
                return Err(SandboxError::SameKey { first, again });
            }
            let hosts = ssh::reach(&entry.hosts, &names)?;
            known_hosts.push_str(&ssh::known_hosts(&hosts, &entry.known_hosts, keygen)?);
            identities.push(ssh::Identity { public, hosts });
        }
        let keys = ssh.iter().zip(keys).map(|(entry, key)| ssh::AgentKey {
            key,
            hosts: entry.hosts.clone(),
            known_hosts: entry.known_hosts.clone(),
        });
        let keys = keys.collect();
        let agent = ssh::Agent::prepare(&places.agent, self.tools.ssh_add.path()?, keys)?;
        Ok(Keyed {
            identities,
            known_hosts,
            agent,
        })
    }

    /// What goes before the rest when the session has an ssh agent: it runs inside the
    /// session's unit, out of the session's sight, and ends with it.
    fn agent(&self, seen: &Seen) -> Result<Option<Vec<OsString>>, SandboxError> {
        let Some(keyed) = &seen.keyed else {
            return Ok(None);
        };
        let mut args: Vec<OsString> = ["/bin/sh", "-c", ssh::AGENT].map(Into::into).into();
        args.push(keyed.agent.dir().into());
        args.push(self.tools.ssh_agent.path()?.into());
        args.push(self.tools.ssh_add.path()?.into());
        args.push(keyed.agent.keys().to_string().into());
        Ok(Some(args))
    }

    /// What goes before a command that is to run in the sandbox.
    fn around(&self, seen: &Seen, host: &Host, home: &Path) -> Result<Vec<OsString>, SandboxError> {
        let tools = &self.tools;
        let devenv = visible("devenv", tools.devenv.path()?)?;
        let mut args: Vec<OsString> = ["/bin/sh", "-c", guard::GUARDED].map(Into::into).into();
        args.push(seen.places.guard.clone().into());
        args.push(tools.socat.path()?.into());
        // The operator's environment ends here: what sets the sandbox up can be looked at
        // from inside.
        args.extend(["env", "-i"].map(Into::into));
        let filter = host.addresses.filter(seen.ssh_addresses().as_deref());
        args.extend(network(tools, filter)?);
        args.extend(bubble::arguments(seen, host, home, &devenv));
        Ok(args)
    }
}

/// A network of its own, closed by `filter`, up to bubblewrap's arguments.
fn network(tools: &Tools, filter: String) -> Result<Vec<OsString>, Missing> {
    let mut args: Vec<OsString> = vec![tools.pasta.path()?.into()];
    // No port leads from the sandbox to the host or back.
    args.extend(["--config-net", "--no-map-gw", "--quiet"].map(Into::into));
    args.extend(["-t", "none", "-u", "none", "-T", "none", "-U", "none"].map(Into::into));
    args.extend(["--", "/bin/sh", "-c", CLOSED, "closed"].map(Into::into));
    args.push(tools.nft.path()?.into());
    args.push(filter.into());
    args.push(tools.bwrap.path()?.into());
    Ok(args)
}

/// The box of one errand: a program that runs once, with a secret in its environment,
/// outside every session's sandbox. Its network is a session's: the internet, and nothing
/// on this computer.
#[derive(Debug)]
pub struct Errand {
    line: Vec<OsString>,
    path: PathBuf,
    /// Whether it keeps state, at [`ERRAND_STATE`].
    state: bool,
}

impl Errand {
    /// For `program`, which must be in the store or `/usr`, where it is really. It runs by
    /// the first link on the way there that is in one of them, which a program that is more
    /// than one, as coreutils is, needs to know which it is. So do the `tools` that it runs,
    /// whose directories are its `PATH`, after its own; and it works on `work`, if given.
    pub fn new(
        tools: &Tools,
        program: &Path,
        others: &[PathBuf],
        work: Option<&Work>,
    ) -> Result<Self, SandboxError> {
        if let Some(missing) = tools.missing_for_errand() {
            return Err(missing.into());
        }
        let program = seen_by_errand(program)?;
        let mut path: Vec<PathBuf> = Vec::new();
        let others = others.iter().map(|other| seen_by_errand(other));
        let others = others.collect::<Result<Vec<_>, _>>()?;
        for kept in [&program].into_iter().chain(&others) {
            let dir = kept
                .parent()
                .ok_or_else(|| SandboxError::Unseen(kept.clone()))?;
            if !path.iter().any(|had| had == dir) {
                path.push(dir.to_owned());
            }
        }
        let path = std::env::join_paths(&path).map_err(|_| {
            let joined = path
                .iter()
                .find(|dir| dir.as_os_str().as_bytes().contains(&b':'));
            SandboxError::Colon(joined.cloned().unwrap_or_default())
        })?;
        let host = host()?;
        let mut line = network(tools, host.addresses.filter(None))?;
        line.extend(bubble::errand_arguments(&host, work));
        line.push(program.into());
        Ok(Self {
            line,
            path: path.into(),
            state: work.is_some_and(|work| work.state.is_some()),
        })
    }

    /// The program with `args`, in its box. Its environment is empty but for `PATH`, which
    /// is the program's own directory, `HOME`, `LANG`, and `TOFU_STATE` where its state is,
    /// if it keeps any: what else it needs goes in with [`Command::env`], never in an
    /// argument.
    pub fn command(&self, args: &[String]) -> Command {
        let [first, rest @ ..] = &self.line[..] else {
            unreachable!("an errand has a box");
        };
        let mut command = Command::new(first);
        command.args(rest).args(args).env_clear();
        command.env("PATH", &self.path);
        command.env("HOME", bubble::ERRAND_HOME);
        command.env("LANG", "C.UTF-8");
        if self.state {
            command.env("TOFU_STATE", bubble::ERRAND_STATE);
        }
        command
    }
}

/// A box of its own that reads the repo's `.git` at [`bubble::GIT_DIR`], read-only, for
/// git and the `programs` that it runs: the command line up to the first of them, where
/// the `.git` is in it, and where each program is in it.
pub fn git_box(tools: &Tools, programs: &[&Path], git_dir: &Path) -> Result<GitBox, SandboxError> {
    let bwrap = tools.bwrap.path()?;
    let programs = programs.iter().map(|program| seen_by_errand(program));
    let mut line: Vec<OsString> = vec![bwrap.into()];
    line.extend(bubble::git_arguments(&host()?, git_dir));
    Ok(GitBox {
        line,
        git_dir: bubble::GIT_DIR.into(),
        programs: programs.collect::<Result<_, _>>()?,
    })
}

/// A command line that runs a program in git's box, where the repo's `.git` is in it, and
/// where the programs are.
#[derive(Debug, Clone)]
pub struct GitBox {
    pub line: Vec<OsString>,
    pub git_dir: PathBuf,
    pub programs: Vec<PathBuf>,
}

/// Where an errand runs `program` from: the first link on its way that can't change, if
/// it leads into the store or `/usr`, where it is really.
fn seen_by_errand(program: &Path) -> Result<PathBuf, SandboxError> {
    let real = program.canonicalize()?;
    let kept = program::unchanging(program);
    for path in kept.iter().chain([&real]) {
        if path.as_os_str().as_bytes().contains(&b'=') {
            return Err(SandboxError::Equals(path.clone()));
        }
    }
    let seen = program::FIXED.iter().any(|dir| real.starts_with(dir));
    match (seen, kept) {
        (true, Some(program)) if program.parent().is_some() => Ok(program),
        _ => Err(SandboxError::Unseen(real)),
    }
}

/// A sandbox that works, for one session.
#[derive(Debug)]
pub struct Sandbox {
    /// The session's ssh agent, and what runs it.
    agent: Option<(ssh::Agent, Vec<OsString>)>,
    around: Vec<OsString>,
    devenv: PathBuf,
    told: String,
}

impl Sandbox {
    /// A command line that runs this one in the sandbox. If the sandbox has an ssh agent,
    /// that waits for its key, which [`give_key`](Self::give_key) gives it once the
    /// command runs.
    pub fn command<S: Into<OsString>>(&self, inside: impl IntoIterator<Item = S>) -> Vec<OsString> {
        let agent = self.agent.iter().flat_map(|(_, args)| args.iter().cloned());
        agent.chain(self.without_agent(inside)).collect()
    }

    fn without_agent<S: Into<OsString>>(
        &self,
        inside: impl IntoIterator<Item = S>,
    ) -> Vec<OsString> {
        let inside = inside.into_iter().map(Into::into);
        self.around.iter().cloned().chain(inside).collect()
    }

    /// Once the command runs, give its ssh agent, if it has one, the keys. Without them the
    /// command waits, and then fails.
    pub fn give_key(&self, limit: Duration) -> Result<(), SandboxError> {
        match &self.agent {
            Some((agent, _)) => agent.load(limit),
            None => Ok(()),
        }
    }

    /// The program that enters the repo's tools.
    pub fn devenv(&self) -> &OsStr {
        self.devenv.as_os_str()
    }

    /// What the session must know about where it is.
    pub fn told(&self) -> &str {
        &self.told
    }
}

/// The directory of the repo's git hooks, which the operator's own git runs. One that is
/// missing is made, or else the session could make it.
fn hooks(repo: &Path) -> Result<Option<PathBuf>, SandboxError> {
    let git = repo.join(".git");
    match unless_missing(fs::symlink_metadata(&git))? {
        None => Ok(None),
        Some(found) if found.is_dir() => {
            let hooks = git.join("hooks");
            real_dir(&hooks)?;
            Ok(Some(hooks))
        }
        Some(_) => Err(SandboxError::NoMainCheckout(git)),
    }
}

/// Where a program is really, if that is in a directory that every sandbox has.
fn visible(name: &'static str, path: &Path) -> Result<PathBuf, SandboxError> {
    let path = path.canonicalize()?;
    if ["/nix", "/usr"].iter().any(|dir| path.starts_with(dir)) {
        return Ok(path);
    }
    Err(SandboxError::Hidden { name, path })
}

fn host() -> io::Result<Host> {
    let own = fs::metadata("/proc/self")?;
    let (uid, gid) = (own.uid(), own.gid());
    let passwd = fs::read_to_string("/etc/passwd")?;
    let link = |name: &str| {
        let path = Path::new("/").join(name);
        fs::read_link(&path).ok().map(|to| (path, to))
    };
    Ok(Host {
        user: user(&passwd, uid).unwrap_or_else(|| uid.to_string()),
        uid,
        gid,
        links: ["bin", "sbin", "lib", "lib64"]
            .into_iter()
            .filter_map(link)
            .collect(),
        addresses: Addresses::read()?,
    })
}

fn user(passwd: &str, uid: u32) -> Option<String> {
    let mut users = passwd.lines().map(|line| line.split(':'));
    users.find_map(|mut user| {
        let name = user.next()?;
        (user.nth(1)?.parse() == Ok(uid)).then(|| name.to_owned())
    })
}

/// Give a home without git settings the name and address for its commits, and no more of
/// the operator's settings.
fn introduce(home: &Path, identity: impl Fn(&str) -> Option<String>) -> io::Result<()> {
    let file = home.join(".gitconfig");
    if unless_missing(fs::symlink_metadata(&file))?.is_some() {
        return Ok(());
    }
    let quoted = |text: String| text.replace('\\', r"\\").replace('"', "\\\"");
    let line = |key| identity(key).map(|value| format!("\t{key} = \"{}\"\n", quoted(value)));
    let lines: String = ["name", "email"].into_iter().filter_map(line).collect();
    match lines.is_empty() {
        true => Ok(()),
        false => fs::write(file, format!("[user]\n{lines}")),
    }
}

/// Not finding one is no reason not to start: git says itself what it misses.
fn git_identity(key: &str) -> Option<String> {
    const LIMIT: Duration = Duration::from_secs(5);
    let mut git = Command::new("git");
    git.args(["config", "--global", "--get", &format!("user.{key}")]);
    let value = call(&mut git, LIMIT).ok()?;
    Some(value.trim().to_owned()).filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn hooks_are_made_but_never_followed() {
        let root = tempfile::tempdir().unwrap();
        let repo = |name: &str| {
            let dir = root.path().join(name);
            fs::create_dir(&dir).unwrap();
            dir
        };
        assert_eq!(hooks(&repo("no-git")).unwrap(), None);
        let plain = repo("plain");
        fs::create_dir(plain.join(".git")).unwrap();
        let made = plain.join(".git/hooks");
        assert_eq!(hooks(&plain).unwrap(), Some(made.clone()));
        assert!(made.is_dir());

        fs::remove_dir(&made).unwrap();
        symlink(root.path(), &made).unwrap();
        assert!(hooks(&plain).is_err());
        let worktree = repo("worktree");
        fs::write(worktree.join(".git"), "gitdir: /elsewhere").unwrap();
        let error = hooks(&worktree).unwrap_err().to_string();
        assert!(error.contains("main checkout"), "{error}");
        let linked = repo("linked");
        symlink(plain.join(".git"), linked.join(".git")).unwrap();
        assert!(hooks(&linked).is_err());
    }

    #[test]
    fn a_missing_program_or_key_is_named_before_anything_is_made() {
        let root = tempfile::tempdir().unwrap();
        let tools = Tools::find(OsStr::new("/no/such/directory"));
        let home = root.path().to_owned();
        let private = Private::new(None, []);
        let sandboxes = Sandboxes::new(tools, private, Some(home.clone()), home.clone());
        let repo = Repo {
            name: "utsikt".parse().unwrap(),
            dir: home.clone(),
            read: vec![],
            memory: repos::Bytes::gb(8),
            ssh: vec![],
            color: None,
            commands: Default::default(),
        };
        let places = Places {
            home: home.join("home"),
            door: home.join("door"),
            guard: home.join("guard"),
            agent: home.join("agent"),
        };
        let error = sandboxes
            .prepare(&repo, places.clone(), vec![])
            .unwrap_err();
        let expected = "pasta is not on the PATH of the ludwig daemon";
        assert_eq!(error.to_string(), expected);
        assert_eq!(fs::read_dir(&home).unwrap().count(), 0);

        let key = || vec![Secret::new(zeroize::Zeroizing::new(b"key".to_vec()))];
        let error = sandboxes.prepare(&repo, places.clone(), key()).unwrap_err();
        let expected = "the session may use 0 ssh keys, but 1 were given";
        assert_eq!(error.to_string(), expected);
        let entry = |key: &str, host: &str| repos::Ssh {
            key: key.parse().unwrap(),
            hosts: vec![host.parse().unwrap()],
            known_hosts: "/k".into(),
        };
        let keyed = Repo {
            ssh: vec![
                entry("k1", "admin@stage.local"),
                entry("k2", "admin@prod.local"),
            ],
            ..repo
        };
        let error = sandboxes
            .prepare(&keyed, places.clone(), vec![])
            .unwrap_err();
        let expected = "the session may use 2 ssh keys, but 0 were given";
        assert_eq!(error.to_string(), expected);
        let error = sandboxes
            .prepare(&keyed, places.clone(), key())
            .unwrap_err();
        let expected = "the session may use 2 ssh keys, but 1 were given";
        assert_eq!(error.to_string(), expected);
        let two = key().into_iter().chain(key()).collect();
        let error = sandboxes.prepare(&keyed, places, two).unwrap_err();
        assert_eq!(
            error.to_string(),
            "pasta is not on the PATH of the ludwig daemon"
        );
        assert_eq!(fs::read_dir(home).unwrap().count(), 0);
    }

    #[test]
    fn a_program_in_the_operators_home_is_not_seen() {
        let root = tempfile::tempdir().unwrap();
        let error = visible("devenv", root.path()).unwrap_err().to_string();
        assert!(error.starts_with("devenv is /"), "{error}");
        assert!(visible("env", Path::new("/usr/bin/env")).is_ok());
    }

    #[test]
    fn a_new_home_gets_the_name_for_commits_and_keeps_what_it_has() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join(".gitconfig");
        introduce(home.path(), |_| None).unwrap();
        assert!(!file.exists());
        let identity = |key: &str| (key == "name").then(|| r#"Nan "N" \ette"#.to_owned());
        introduce(home.path(), identity).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(text, "[user]\n\tname = \"Nan \\\"N\\\" \\\\ette\"\n");
        introduce(home.path(), |_| Some("other".into())).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }

    #[test]
    fn a_user_is_found_by_its_number() {
        let passwd = "root:x:0:0::/root:/bin/sh\nnannette:x:1000:1000::/home/n:/bin/zsh\n";
        assert_eq!(user(passwd, 1000).as_deref(), Some("nannette"));
        assert_eq!(user(passwd, 100), None);
    }

    #[test]
    fn an_errand_runs_only_what_its_box_can_see() {
        let tools = Tools::find(OsStr::new("/no/such/directory"));
        let error = Errand::new(&tools, Path::new("/usr/bin/env"), &[], None).unwrap_err();
        assert_eq!(
            error.to_string(),
            "pasta is not on the PATH of the ludwig daemon"
        );
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let tools = Tools {
            pasta: Program::find("env", OsStr::new("/usr/bin")),
            nft: Program::find("env", OsStr::new("/usr/bin")),
            bwrap: Program::find("env", OsStr::new("/usr/bin")),
            ..Tools::find(OsStr::new("/no/such/directory"))
        };
        let program = root.path().join("bin/gh");
        fs::write(&program, "").unwrap();
        let error = Errand::new(&tools, &program, &[], None)
            .unwrap_err()
            .to_string();
        assert!(
            error.ends_with("which is all that an errand sees"),
            "{error}"
        );
        let named = bin.join("a=b");
        fs::write(&named, "").unwrap();
        let error = Errand::new(&tools, &named, &[], None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("env would take for a variable"), "{error}");
        // Where it is really counts.
        symlink("/usr/bin/env", bin.join("linked")).unwrap();
        let error = Errand::new(
            &tools,
            Path::new("/usr/bin/env"),
            std::slice::from_ref(&program),
            None,
        );
        let error = error.unwrap_err().to_string();
        assert!(
            error.ends_with("which is all that an errand sees"),
            "a tool too: {error}"
        );
        let errand = Errand::new(&tools, &bin.join("linked"), &[], None).unwrap();
        let command = errand.command(&["-0".into()]);
        let args: Vec<_> = command.get_args().collect();
        // By the first link on the way there that can't change, which is in /usr.
        let kept = Path::new("/usr/bin/env");
        assert_eq!(args[args.len() - 2..], [kept.as_os_str(), OsStr::new("-0")]);
        let envs: Vec<_> = command.get_envs().collect();
        let dir = OsStr::new("/usr/bin");
        let expected = [
            (OsStr::new("HOME"), Some(OsStr::new("/home/errand"))),
            (OsStr::new("LANG"), Some(OsStr::new("C.UTF-8"))),
            (OsStr::new("PATH"), Some(dir)),
        ];
        assert_eq!(envs, expected);

        // The tools' directories follow the program's, each once.
        let sh = Path::new("/usr/bin/sh");
        let errand = Errand::new(&tools, &bin.join("linked"), &[sh.into(), sh.into()], None);
        let command = errand.unwrap().command(&[]);
        let path = command.get_envs().find(|(n, _)| *n == "PATH");
        assert_eq!(path.unwrap().1, Some(OsStr::new("/usr/bin")));
    }
}
