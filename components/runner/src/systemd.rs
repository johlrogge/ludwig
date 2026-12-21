use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use bus::RepoName;
use chrono::{DateTime, Utc};
use repos::{Bytes, Repo};

use crate::call::{CallError, call};
use crate::group::{groups, processes, usage};
use crate::trace::{FailedUnit, SESSION, Trace, UNIT, unless_missing};
use crate::{Conversation, Found, Instance, Run, RunId, TOTAL_MEMORY, Units, UnitsError};

/// How many seconds a session has to end when it is asked to, before it is killed. The
/// page says after 30 that it didn't see a stop happen.
const STOP_TIMEOUT: u32 = 15;

/// How long systemd may take to answer. A start waits until the session's first process
/// runs, and gets more.
const ANSWER_LIMIT: Duration = Duration::from_secs(5);
const START_LIMIT: Duration = Duration::from_secs(30);

/// The longest path that a socket can have.
const MAX_SOCKET_PATH: usize = 107;

/// The shells that understand [`SESSION`]. For another one, `/bin/sh` runs it.
const POSIX_SHELLS: [&str; 5] = ["bash", "dash", "ksh", "sh", "zsh"];

const LISTED: &str = "--property=Id,ActiveState,Result,InvocationID,MainPID,WorkingDirectory,\
                      MemoryMax,ActiveEnterTimestamp,StateChangeTimestamp";

/// The programs that the units need, by their full paths: what the daemon finds is not
/// what a session would. Seeing and stopping sessions takes only `systemctl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Programs {
    systemctl: Program,
    systemd_run: Program,
    dtach: Program,
    devenv: Program,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Program {
    name: &'static str,
    path: Option<PathBuf>,
}

impl Program {
    fn path(&self) -> Result<&Path, UnitsError> {
        self.path.as_deref().ok_or_else(|| self.missing())
    }

    fn missing(&self) -> UnitsError {
        let name = self.name;
        UnitsError(format!("{name} is not on the PATH of the ludwig daemon"))
    }
}

impl Programs {
    /// `path` is the daemon's `PATH`.
    pub fn find(path: &OsStr) -> Self {
        let find = |name| Program {
            name,
            path: std::env::split_paths(path)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(name))
                .find(|file| is_program(file)),
        };
        Self {
            systemctl: find("systemctl"),
            systemd_run: find("systemd-run"),
            dtach: find("dtach"),
            devenv: find("devenv"),
        }
    }

    /// Why no session can be started, if that is so.
    pub fn problem(&self) -> Option<String> {
        let all = [
            &self.systemctl,
            &self.systemd_run,
            &self.dtach,
            &self.devenv,
        ];
        let missing = all.into_iter().find(|program| program.path.is_none())?;
        Some(format!("cannot start sessions: {}", missing.missing()))
    }
}

fn is_program(file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
}

/// Transient units of the operator's systemd, with dtach holding a terminal in each.
pub struct SystemdUnits {
    programs: Programs,
    instance: Instance,
    /// Where the operator's systemd listens. The daemon's `XDG_RUNTIME_DIR` may be another.
    bus_dir: PathBuf,
    groups: PathBuf,
}

impl SystemdUnits {
    pub fn new(programs: Programs, instance: Instance) -> io::Result<Self> {
        let uid = fs::metadata("/proc/self")?.uid();
        Ok(Self {
            programs,
            bus_dir: format!("/run/user/{uid}").into(),
            groups: groups(uid, &instance),
            instance,
        })
    }

    fn systemctl(&self, args: &[&str]) -> Result<String, UnitsError> {
        self.call(&self.programs.systemctl, args, ANSWER_LIMIT)?
            .map_err(in_words)
    }

    fn call<S: AsRef<OsStr>>(
        &self,
        program: &Program,
        args: &[S],
        limit: Duration,
    ) -> Result<Result<String, CallError>, UnitsError> {
        let mut command = Command::new(program.path()?);
        command
            .arg("--user")
            .args(args)
            .env("XDG_RUNTIME_DIR", &self.bus_dir)
            .env("LC_ALL", "C");
        Ok(call(&mut command, limit))
    }

    /// The operator's login shell, as his systemd knows it. The daemon's own `SHELL` is
    /// the one of the devenv it runs in.
    fn login_shell(&self) -> Result<PathBuf, UnitsError> {
        let environment = self.systemctl(&["show-environment"])?;
        Ok(posix_shell(&environment))
    }

    /// An empty place for the terminal and the trace, and a `dtach` to join it with.
    fn prepare(&self, repo: &RepoName, dtach: &Path) -> io::Result<()> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(self.instance.terminals())?;
        self.trace(repo).clear()?;
        let link = self.instance.dtach();
        for old in [&link, &self.instance.terminal(repo)] {
            unless_missing(fs::remove_file(old))?;
        }
        symlink(dtach, link)
    }

    fn trace(&self, repo: &RepoName) -> Trace {
        Trace::new(self.instance.trace(repo))
    }

    /// What there is now. systemd, the kernel and the trace are asked one after the other,
    /// so a run that starts or ends meanwhile can look like something else.
    fn look(&self, repos: &[Repo]) -> Result<Vec<Found>, UnitsError> {
        let args = ["show", "--timestamp=unix", LISTED, "--"];
        let text = self.systemctl(&[&args[..], &[&self.instance.units()]].concat())?;
        let units = parse_shown(&text);
        let found = |repo: RepoName| {
            let id = self.instance.unit(&repo);
            let unit = units.iter().find(|unit| unit.get("Id") == id);
            let run = self.run_of(&repo, unit);
            Found { repo, run }
        };
        let others = units
            .iter()
            .filter_map(|unit| self.instance.repo(unit.get("Id")))
            .filter(|name| !repos.iter().any(|repo| repo.name == *name))
            .map(found)
            .filter(|found| !matches!(found.run, Ok(Run::Stopped | Run::Failed { .. })));
        let listed = repos.iter().map(|repo| found(repo.name.clone()));
        Ok(listed.chain(others).collect())
    }

    fn run_of(&self, repo: &RepoName, unit: Option<&Shown>) -> Result<Run, UnitsError> {
        let id = self.instance.unit(repo);
        let group = self.groups.join(&id);
        let cannot_tell = |e: io::Error| UnitsError(format!("cannot tell what {id} does: {e}"));
        if let Some(unit) = unit.filter(|unit| unit.is_running()) {
            let gone = || UnitsError(format!("{id} has no processes, but systemd says it runs"));
            return Ok(Run::Running {
                id: RunId(unit.get("InvocationID").to_owned()),
                since: unit.started()?,
                usage: usage(&group).map_err(cannot_tell)?.ok_or_else(gone)?,
                dir: unit.dir(),
                limit: unit.limit()?,
            });
        }
        match processes(&group).map_err(cannot_tell)? {
            0 => {}
            processes => return Ok(Run::LeftBehind { processes }),
        }
        let failed = unit.filter(|unit| unit.get("ActiveState") == "failed");
        let failed = failed.map(|unit| {
            Ok(FailedUnit {
                at: unit.time("StateChangeTimestamp")?,
                result: unit.get("Result"),
            })
        });
        let outcome = self.trace(repo).outcome(failed.transpose()?);
        outcome.map_err(cannot_tell)
    }
}

/// Whether it can come from looking while something changed.
fn is_doubtful(found: &Found) -> bool {
    matches!(
        found.run,
        Err(_) | Ok(Run::LeftBehind { .. } | Run::Failed { at: None, .. })
    )
}

fn in_words(error: CallError) -> UnitsError {
    UnitsError(error.to_string())
}

impl Units for SystemdUnits {
    fn start(&self, repo: &Repo, conversation: Conversation) -> Result<(), UnitsError> {
        let terminal = self.instance.terminal(&repo.name);
        if terminal.as_os_str().len() > MAX_SOCKET_PATH {
            let path = terminal.display();
            return Err(UnitsError(format!("{path} is too long for a socket")));
        }
        if !repo.dir.is_dir() {
            let dir = repo.dir.display();
            return Err(UnitsError(format!("there is no directory {dir}")));
        }
        let (dtach, devenv) = (self.programs.dtach.path()?, self.programs.devenv.path()?);
        self.programs.systemd_run.path()?;
        let shell = self.login_shell()?;
        let kickoff = repo.dir.join("KICKOFF.md").exists();
        let claude = claude(conversation, kickoff);
        let mut session = vec![shell.into(), "-l".into()];
        session.extend(["-c", SESSION].map(OsString::from));
        session.push(self.instance.trace(&repo.name).into());
        session.extend([devenv.into(), "shell".into(), "--".into()]);
        session.extend(claude.into_iter().map(OsString::from));
        let args = unit(&self.instance, dtach, repo, session);

        let terminals = self.instance.terminals().display();
        self.prepare(&repo.name, dtach)
            .map_err(|e| UnitsError(format!("cannot prepare {terminals}: {e}")))?;
        // Only a unit that failed is still there to reset, and if this didn't help, the
        // start below fails and says so.
        let _ = self.systemctl(&["reset-failed", &self.instance.unit(&repo.name)]);
        self.systemctl(&[
            "set-property",
            "--runtime",
            &self.instance.slice(),
            &format!("MemoryMax={}", TOTAL_MEMORY.0),
        ])?;
        match self.call(&self.programs.systemd_run, &args, START_LIMIT)? {
            Ok(_) => Ok(()),
            Err(e @ CallError::TimedOut { .. }) => {
                let error = format!("{e}, so the session may or may not have started");
                Err(UnitsError(error))
            }
            Err(e) => Err(in_words(e)),
        }
    }

    fn stop(&self, repo: &RepoName) -> Result<(), UnitsError> {
        let trace = self.trace(repo);
        let cannot_note = |e| UnitsError(format!("cannot note the stop of {repo}: {e}"));
        trace.ask().map_err(cannot_note)?;
        let unit = self.instance.unit(repo);
        let args = ["stop", "--no-block", &unit];
        match self.call(&self.programs.systemctl, &args, ANSWER_LIMIT) {
            Ok(Ok(_)) => Ok(()),
            // It may have been asked, so the note stays true.
            Ok(Err(e @ CallError::TimedOut { .. })) => {
                let error = format!("{e}, so {repo} may or may not be stopping");
                Err(UnitsError(error))
            }
            not_asked => {
                trace.take_back().map_err(cannot_note)?;
                not_asked?.map(drop).map_err(in_words)
            }
        }
    }

    fn list(&self, repos: &[Repo]) -> Result<Vec<Found>, UnitsError> {
        if repos.is_empty() && !self.instance.terminals().exists() {
            // Nothing was ever started, and systemd need not be there.
            return Ok(Vec::new());
        }
        let found = self.look(repos)?;
        if found.iter().any(is_doubtful) {
            return self.look(repos);
        }
        Ok(found)
    }
}

/// The arguments for `systemd-run --user`. `session` is what runs in the terminal.
fn unit(instance: &Instance, dtach: &Path, repo: &Repo, session: Vec<OsString>) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "--quiet".to_owned(),
        format!("--unit={}", instance.unit(&repo.name)),
        format!("--slice={}", instance.slice()),
        format!("--description=Ludwig's session of {}", repo.name),
        // A `$` in an argument is not for systemd to replace.
        "--expand-environment=no".to_owned(),
        // Fails here if the program can't be run.
        "--property=Type=exec".to_owned(),
        format!("--property=MemoryMax={}", repo.memory.0),
        // One process that is killed for its memory, such as a compiler, doesn't end the
        // session.
        "--property=OOMPolicy=continue".to_owned(),
        format!("--property=TimeoutStopSec={STOP_TIMEOUT}"),
        "--setenv=TERM=xterm-256color".to_owned(),
        // Ludwig's own shell starts a daemon, but not for a session.
        "--setenv=LUDWIG_STARTING=1".to_owned(),
    ]
    .map(OsString::from)
    .into();
    let mut dir = OsString::from("--working-directory=");
    dir.push(&repo.dir);
    args.push(dir);

    args.extend(["--", "/bin/sh", "-c", UNIT].map(OsString::from));
    args.push(instance.trace(&repo.name).into());
    args.extend([dtach.into(), "-N".into()]);
    args.extend([instance.terminal(&repo.name).into(), "-z".into()]);
    args.extend(session);
    args
}

/// Claude Code's command line.
fn claude(conversation: Conversation, kickoff: bool) -> Vec<String> {
    let mut args = vec!["claude", "--permission-mode", "auto"];
    let prompt = match conversation {
        Conversation::New => first_prompt(kickoff),
        Conversation::Latest => {
            args.push("--continue");
            RESUME_PROMPT.to_owned()
        }
    };
    let args = args.into_iter().map(str::to_owned);
    args.chain([prompt]).collect()
}

/// What ran in the background ended with the session before this one.
const RESUME_PROMPT: &str = "Ludwig started this session again in the background; the \
    operator can join it in a terminal. Run `ludwig inbox --open` for messages that still \
    need a reply, and start `ludwig inbox` in the background again. Then go on with what \
    was in progress.";

fn first_prompt(kickoff: bool) -> String {
    let kickoff = if kickoff {
        " KICKOFF.md says what this repo's first session needs to know."
    } else {
        ""
    };
    format!(
        "Ludwig started this session in the background; the operator can join it in a \
         terminal. Read CLAUDE.md.{kickoff} Run `ludwig inbox --open` for messages that \
         still need a reply, and keep `ludwig inbox` running in the background: start it \
         again each time it returns. Then tell the operator with `ludwig say` that this \
         session is up."
    )
}

fn posix_shell(environment: &str) -> PathBuf {
    let shell = environment.lines().find_map(|l| l.strip_prefix("SHELL="));
    let shell = shell.map(Path::new).filter(|shell| {
        let name = shell.file_name().and_then(OsStr::to_str);
        shell.is_absolute() && name.is_some_and(|name| POSIX_SHELLS.contains(&name))
    });
    shell.unwrap_or(Path::new("/bin/sh")).to_owned()
}

/// A unit's properties, as `systemctl show` prints them.
struct Shown<'a>(HashMap<&'a str, &'a str>);

fn parse_shown(text: &str) -> Vec<Shown<'_>> {
    let units = text.split("\n\n").filter(|unit| !unit.trim().is_empty());
    let properties = units.map(|unit| unit.lines().filter_map(|l| l.split_once('=')));
    properties.map(|p| Shown(p.collect())).collect()
}

impl Shown<'_> {
    /// Empty if there is none, as systemctl has it for a unit that doesn't exist.
    fn get(&self, property: &str) -> &str {
        self.0.get(property).copied().unwrap_or_default()
    }

    /// Starting and stopping count: processes may be there.
    fn is_running(&self) -> bool {
        !matches!(self.get("ActiveState"), "inactive" | "failed" | "")
    }

    fn started(&self) -> Result<DateTime<Utc>, UnitsError> {
        // The first is missing while the unit is starting.
        self.time("ActiveEnterTimestamp")
            .or_else(|_| self.time("StateChangeTimestamp"))
    }

    /// Where it runs now. The directory may have been moved since it started.
    fn dir(&self) -> PathBuf {
        let link = format!("/proc/{}/cwd", self.get("MainPID"));
        fs::read_link(link).unwrap_or_else(|_| self.get("WorkingDirectory").into())
    }

    fn limit(&self) -> Result<Bytes, UnitsError> {
        let text = self.get("MemoryMax");
        let bytes = text.parse().map(Bytes);
        bytes.map_err(|_| UnitsError(format!("systemctl gave MemoryMax as {text:?}")))
    }

    fn time(&self, property: &str) -> Result<DateTime<Utc>, UnitsError> {
        let text = self.get(property);
        let seconds = text.strip_prefix('@').and_then(|s| s.parse().ok());
        let time = seconds.and_then(|seconds| DateTime::from_timestamp(seconds, 0));
        time.ok_or_else(|| UnitsError(format!("systemctl gave {property} as {text:?}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(seconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(seconds, 0).unwrap()
    }

    fn units(root: &Path) -> SystemdUnits {
        let programs = Programs::find(OsStr::new("/no/such/directory"));
        let instance = Instance::new(Path::new("/data"), root);
        let mut units = SystemdUnits::new(programs, instance).unwrap();
        units.groups = root.join("groups");
        units
    }

    fn name(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    fn unit_args(name: &str, dir: &str, session: &[&str]) -> Vec<String> {
        let instance = Instance::new(Path::new("/data"), Path::new("/run/user/1000"));
        let repo = Repo {
            name: name.parse().unwrap(),
            dir: dir.into(),
            memory: Bytes::gb(16),
        };
        let session = session.iter().map(OsString::from).collect();
        let args = unit(&instance, Path::new("/nix/dtach"), &repo, session);
        let args = args.into_iter().map(|arg| arg.into_string().unwrap());
        args.collect()
    }

    #[test]
    fn a_unit_has_its_limits_and_nothing_of_the_daemons_environment() {
        let args = unit_args("mdma", "/projects/mdma", &[]);
        for arg in [
            "--property=MemoryMax=17179869184",
            "--property=OOMPolicy=continue",
            "--property=TimeoutStopSec=15",
            "--working-directory=/projects/mdma",
        ] {
            assert!(args.iter().any(|a| a == arg), "{arg} in {args:?}");
        }
        let environment = args.iter().filter(|a| a.starts_with("--setenv"));
        let environment: Vec<_> = environment.map(String::as_str).collect();
        let expected = ["--setenv=TERM=xterm-256color", "--setenv=LUDWIG_STARTING=1"];
        assert_eq!(environment, expected);
    }

    #[test]
    fn names_and_prompts_are_arguments_and_never_part_of_a_script() {
        let prompt = "$(reboot) `reboot` 'x' \"y\" %h";
        let args = unit_args("a; reboot", "/p/$HOME; reboot", &["claude", prompt]);
        let command = args.iter().position(|a| a == "--").unwrap() + 1;
        let command: Vec<_> = args[command..].iter().map(String::as_str).collect();
        let [sh, c, script, trace, dtach, n, socket, z, session @ ..] = &command[..] else {
            panic!("{command:?}");
        };
        assert_eq!([sh, c, script], [&"/bin/sh", &"-c", &UNIT]);
        assert_eq!([dtach, n, z], [&"/nix/dtach", &"-N", &"-z"]);
        assert!(trace.ends_with(r"/a\x3b\x20reboot"), "{trace}");
        assert!(socket.ends_with(r"/a\x3b\x20reboot.sock"), "{socket}");
        assert_eq!(session, ["claude", prompt]);
    }

    #[test]
    fn every_conversation_gets_a_prompt() {
        for kickoff in [false, true] {
            let args = claude(Conversation::New, kickoff);
            let [_, _, _, prompt] = &args[..] else {
                panic!("{args:?}");
            };
            for part in ["CLAUDE.md", "ludwig inbox --open", "ludwig say"] {
                assert!(prompt.contains(part), "{part}");
            }
            assert_eq!(prompt.contains("KICKOFF.md"), kickoff);
        }
        let args = claude(Conversation::Latest, true);
        let start = ["claude", "--permission-mode", "auto", "--continue"];
        assert_eq!(args[..4], start);
        assert!(args[4].contains("ludwig inbox --open") && args.len() == 5);
    }

    #[test]
    fn the_login_shell_runs_the_session_if_it_can() {
        for (environment, shell) in [
            ("HOME=/home/n\nSHELL=/bin/zsh\nUSER=n\n", "/bin/zsh"),
            ("SHELL=/usr/bin/fish\n", "/bin/sh"),
            ("SHELL=zsh\n", "/bin/sh"),
            ("HOME=/home/n\n", "/bin/sh"),
        ] {
            assert_eq!(posix_shell(environment), Path::new(shell));
        }
    }

    #[test]
    fn programs_are_found_on_the_path_or_named() {
        let root = tempfile::tempdir().unwrap();
        let [first, second] = ["a", "b"].map(|dir| root.path().join(dir));
        let program = |dir: &Path, name: &str| {
            use std::os::unix::fs::PermissionsExt;
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join(name), "").unwrap();
            fs::set_permissions(dir.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        };
        for name in ["devenv", "systemd-run", "systemctl"] {
            program(&second, name);
        }
        fs::create_dir_all(&first).unwrap();
        fs::write(first.join("dtach"), "not a program").unwrap();
        let path = std::env::join_paths([&first, &second]).unwrap();
        assert_eq!(
            Programs::find(&path).problem().unwrap(),
            "cannot start sessions: dtach is not on the PATH of the ludwig daemon"
        );
        program(&second, "dtach");
        let found = Programs::find(&path);
        assert_eq!(found.problem(), None);
        assert_eq!(found.dtach.path().unwrap(), second.join("dtach"));
    }

    const SHOWN: &str = "\
Id=ludwig-1-a.service
ActiveState=active
ActiveEnterTimestamp=@1797861326
StateChangeTimestamp=@1797861327
Result=success
MemoryMax=1073741824
MainPID=0
WorkingDirectory=/projects/a=b

Id=ludwig-1-b.service
ActiveState=inactive
ActiveEnterTimestamp=
MemoryMax=infinity
Result=success
";

    #[test]
    fn units_are_read_from_systemctl() {
        let shown = parse_shown(SHOWN);
        let [a, b] = &shown[..] else {
            panic!("{}", shown.len());
        };
        assert_eq!(a.get("Id"), "ludwig-1-a.service");
        assert_eq!(a.dir(), Path::new("/projects/a=b"));
        assert_eq!(a.limit(), Ok(Bytes::gb(1)));
        assert_eq!(a.started().unwrap(), time(1_797_861_326));
        assert!(a.is_running() && !b.is_running());
        assert!(b.started().is_err() && b.limit().is_err());
        for state in ["activating", "deactivating"] {
            assert!(Shown([("ActiveState", state)].into()).is_running());
        }
    }

    #[test]
    fn a_unit_is_only_done_when_its_control_group_is_empty() {
        let root = tempfile::tempdir().unwrap();
        let units = units(root.path());
        let repo = name("utsikt");
        let group = units.groups.join(units.instance.unit(&repo));
        assert_eq!(units.run_of(&repo, None), Ok(Run::Stopped));
        fs::create_dir_all(&group).unwrap();
        fs::write(group.join("cgroup.procs"), "1\n2\n").unwrap();
        let left = Ok(Run::LeftBehind { processes: 2 });
        assert_eq!(units.run_of(&repo, None), left);
        let ended = Shown([("ActiveState", "failed"), ("Result", "timeout")].into());
        assert_eq!(units.run_of(&repo, Some(&ended)), left);
        fs::write(group.join("cgroup.procs"), "").unwrap();
        assert_eq!(units.run_of(&repo, None), Ok(Run::Stopped));
    }

    #[test]
    fn a_run_whose_control_group_is_gone_uses_nobody_knows_what() {
        let root = tempfile::tempdir().unwrap();
        let shown = parse_shown(SHOWN);
        let run = units(root.path()).run_of(&name("a"), Some(&shown[0]));
        assert!(run.is_err(), "{run:?}");
    }

    #[test]
    fn the_terminals_place_is_private_and_emptied() {
        let root = tempfile::tempdir().unwrap();
        let units = units(root.path());
        let repo = name("utsikt");
        let dtach = Path::new("/nix/dtach");
        units.prepare(&repo, dtach).unwrap();
        let terminal = units.instance.terminal(&repo);
        fs::write(&terminal, "").unwrap();
        fs::write(terminal.with_extension("ended"), "broken").unwrap();
        assert_ne!(units.run_of(&repo, None), Ok(Run::Stopped));
        units.prepare(&repo, dtach).unwrap();
        assert_eq!(units.run_of(&repo, None), Ok(Run::Stopped));
        assert!(!terminal.exists());
        assert_eq!(fs::read_link(units.instance.dtach()).unwrap(), dtach);
        let mode = fs::metadata(units.instance.terminals()).unwrap().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn what_is_missing_is_said_before_anything_runs() {
        let root = tempfile::tempdir().unwrap();
        let repo = |dir: &str| Repo {
            name: name("utsikt"),
            dir: dir.into(),
            memory: Bytes::gb(8),
        };
        let start = |root: &Path, dir| {
            let error = units(root).start(&repo(dir), Conversation::New);
            error.unwrap_err().to_string()
        };
        let deep = PathBuf::from("/x").join("d".repeat(MAX_SOCKET_PATH));
        assert!(start(&deep, "/").ends_with("is too long for a socket"));
        assert_eq!(start(root.path(), "/no/x"), "there is no directory /no/x");
        let missing = "is not on the PATH of the ludwig daemon";
        assert_eq!(start(root.path(), "/"), format!("dtach {missing}"));

        let units = units(root.path());
        assert_eq!(units.list(&[]), Ok(Vec::new()), "nothing was ever started");
        let error = units.list(&[repo("/")]).unwrap_err();
        assert_eq!(error.to_string(), format!("systemctl {missing}"));
        fs::create_dir(units.instance.terminals()).unwrap();
        assert!(units.list(&[]).is_err());
        assert!(units.stop(&name("utsikt")).is_err());
        let run = units.run_of(&name("utsikt"), None);
        assert_eq!(run, Ok(Run::Stopped));
    }
}
