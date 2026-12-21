use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use bus::RepoName;
use chrono::{DateTime, Utc};
use repos::{Bytes, Repo};

use crate::{Conversation, Instance, Run, RunId, Units, UnitsError, Usage, Why};

/// What all sessions of one Ludwig may use together.
const TOTAL_MEMORY: Bytes = Bytes::gb(20);

/// How many seconds a session has to end when it is asked to, before it is killed. The
/// page says after 30 that it didn't see a stop happen.
const STOP_TIMEOUT: u32 = 15;

/// The longest path that a socket can have.
const MAX_SOCKET_PATH: usize = 107;

const CGROUPS: &str = "/sys/fs/cgroup";

/// Runs in the session's terminal, in a login shell of the operator: a unit gets hardly
/// any environment by itself, and must not get the daemon's. It runs its arguments and
/// writes to the file `$0` how that ended, because dtach doesn't say.
const SESSION: &str = r#""$@"
code=$?
{ echo "$code"; cat "/sys/fs/cgroup$(cut -d: -f3- /proc/self/cgroup)/memory.events"; } >|"$0"
"#;

/// The shells that understand [`SESSION`]. For another one, `/bin/sh` runs it.
const POSIX_SHELLS: [&str; 5] = ["bash", "dash", "ksh", "sh", "zsh"];

const LISTED: &str = "--property=Id,ActiveState,Result,InvocationID,ControlGroup,\
                      ActiveEnterTimestamp,StateChangeTimestamp";

/// What a program ends with that was asked to end, by SIGTERM.
const TERMINATED: u8 = 128 + 15;
/// What a program ends with that was killed, by SIGKILL.
const KILLED: u8 = 128 + 9;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("cannot start sessions: {0} is not on the PATH of the ludwig daemon")]
pub struct MissingProgram(&'static str);

/// The programs that the units need, by their full paths: what the daemon finds is not
/// what a session would.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Programs {
    dtach: PathBuf,
    devenv: PathBuf,
    systemd_run: PathBuf,
    systemctl: PathBuf,
}

impl Programs {
    /// `path` is the daemon's `PATH`.
    pub fn find(path: &OsStr) -> Result<Self, MissingProgram> {
        let find = |name: &'static str| {
            std::env::split_paths(path)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(name))
                .find(|file| is_program(file))
                .ok_or(MissingProgram(name))
        };
        Ok(Self {
            dtach: find("dtach")?,
            devenv: find("devenv")?,
            systemd_run: find("systemd-run")?,
            systemctl: find("systemctl")?,
        })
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
}

impl SystemdUnits {
    pub fn new(programs: Programs, instance: Instance) -> io::Result<Self> {
        let uid = fs::metadata("/proc/self")?.uid();
        Ok(Self {
            programs,
            instance,
            bus_dir: format!("/run/user/{uid}").into(),
        })
    }

    fn systemctl<S: AsRef<OsStr>>(
        &self,
        args: impl IntoIterator<Item = S>,
    ) -> Result<String, UnitsError> {
        self.run(&self.programs.systemctl, args)
    }

    fn run<S: AsRef<OsStr>>(
        &self,
        program: &Path,
        args: impl IntoIterator<Item = S>,
    ) -> Result<String, UnitsError> {
        let name = program.file_name().unwrap_or_default().display();
        let output = Command::new(program)
            .arg("--user")
            .args(args)
            .env("XDG_RUNTIME_DIR", &self.bus_dir)
            .env("LC_ALL", "C")
            .output()
            .map_err(|e| UnitsError(format!("cannot run {name}: {e}")))?;
        if !output.status.success() {
            let why = String::from_utf8_lossy(&output.stderr);
            return Err(UnitsError(format!("{name} failed: {}", why.trim())));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// The operator's login shell, as his systemd knows it. The daemon's own `SHELL` is
    /// the one of the devenv it runs in.
    fn login_shell(&self) -> Result<PathBuf, UnitsError> {
        let environment = self.systemctl(["show-environment"])?;
        Ok(posix_shell(&environment))
    }

    /// An empty place for the terminal, and a `dtach` to join it with.
    fn prepare(&self, repo: &RepoName) -> io::Result<()> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(self.instance.terminals())?;
        let link = self.instance.dtach();
        for old in [
            &link,
            &self.instance.terminal(repo),
            &self.instance.ending(repo),
        ] {
            unless_missing(fs::remove_file(old))?;
        }
        symlink(&self.programs.dtach, link)
    }

    fn run_of(&self, repo: &RepoName, unit: &Shown) -> Result<Run, UnitsError> {
        if unit.is_running() {
            return Ok(Run::Running {
                id: RunId(unit.get("InvocationID").to_owned()),
                since: unit.started()?,
                usage: usage(unit.get("ControlGroup"))?,
            });
        }
        let ending = self.instance.ending(repo);
        let ending = read_ending(&ending)
            .map_err(|e| UnitsError(format!("cannot read {}: {e}", ending.display())))?;
        ended(unit, ending)
    }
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
        let shell = self.login_shell()?;
        let terminals = self.instance.terminals().display();
        self.prepare(&repo.name)
            .map_err(|e| UnitsError(format!("cannot prepare {terminals}: {e}")))?;
        // Only a unit that failed is still there to reset, and if this didn't help, the
        // start below fails and says so.
        let _ = self.systemctl(["reset-failed", &self.instance.unit(&repo.name)]);
        self.systemctl([
            "set-property",
            "--runtime",
            &self.instance.slice(),
            &format!("MemoryMax={}", TOTAL_MEMORY.0),
        ])?;
        let kickoff = repo.dir.join("KICKOFF.md").exists();
        let claude = claude(conversation, kickoff);
        let args = unit(&self.instance, &self.programs, repo, &shell, &claude);
        self.run(&self.programs.systemd_run, args).map(drop)
    }

    fn stop(&self, repo: &RepoName) -> Result<(), UnitsError> {
        let unit = self.instance.unit(repo);
        self.systemctl(["stop", "--no-block", &unit]).map(drop)
    }

    fn list(&self, repos: &[Repo]) -> Result<Vec<Run>, UnitsError> {
        let units: Vec<String> = repos.iter().map(|r| self.instance.unit(&r.name)).collect();
        let args = ["show", "--timestamp=unix", LISTED, "--"];
        let text = self.systemctl(args.into_iter().chain(units.iter().map(String::as_str)))?;
        let shown = parse_shown(&text);
        let run = |(repo, unit): (&Repo, &String)| {
            let shown = shown.iter().find(|shown| shown.get("Id") == unit);
            let shown =
                shown.ok_or_else(|| UnitsError(format!("systemctl says nothing of {unit}")))?;
            self.run_of(&repo.name, shown)
        };
        repos.iter().zip(&units).map(run).collect()
    }
}

/// The arguments for `systemd-run --user`.
fn unit(
    instance: &Instance,
    programs: &Programs,
    repo: &Repo,
    shell: &Path,
    claude: &[String],
) -> Vec<OsString> {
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
        // dtach always ends with 1, whatever ended in it.
        "--property=SuccessExitStatus=1".to_owned(),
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
    args.push("--".into());

    args.extend([programs.dtach.clone().into(), "-N".into()]);
    args.extend([instance.terminal(&repo.name).into(), "-z".into()]);
    args.push(shell.into());
    args.extend(["-l", "-c", SESSION].map(OsString::from));
    args.push(instance.ending(&repo.name).into());
    args.push(programs.devenv.clone().into());
    args.extend(["shell", "--"].map(OsString::from));
    args.extend(claude.iter().map(OsString::from));
    args
}

/// Claude Code's command line.
fn claude(conversation: Conversation, kickoff: bool) -> Vec<String> {
    let last = match conversation {
        Conversation::New => first_prompt(kickoff),
        Conversation::Latest => "--continue".to_owned(),
    };
    let mut args = ["claude", "--permission-mode", "auto"]
        .map(str::to_owned)
        .to_vec();
    args.push(last);
    args
}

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

    fn time(&self, property: &str) -> Result<DateTime<Utc>, UnitsError> {
        let text = self.get(property);
        let seconds = text.strip_prefix('@').and_then(|s| s.parse().ok());
        let time = seconds.and_then(|seconds| DateTime::from_timestamp(seconds, 0));
        time.ok_or_else(|| UnitsError(format!("systemctl gave {property} as {text:?}")))
    }
}

/// What [`SESSION`] wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ending {
    at: DateTime<Utc>,
    code: u8,
    /// Whether the kernel killed a process of the session for its memory.
    out_of_memory: bool,
}

fn read_ending(file: &Path) -> io::Result<Option<Ending>> {
    let Some(text) = unless_missing(fs::read_to_string(file))? else {
        return Ok(None);
    };
    let at = fs::metadata(file)?.modified()?.into();
    parse_ending(&text, at).map(Some)
}

fn parse_ending(text: &str, at: DateTime<Utc>) -> io::Result<Ending> {
    let mut lines = text.lines();
    let code = lines.next().and_then(|code| code.parse().ok());
    let code = code.ok_or_else(|| io::Error::other("it has no exit code"))?;
    let kills = lines.find_map(|line| line.strip_prefix("oom_kill "));
    Ok(Ending {
        at,
        code,
        out_of_memory: kills.is_some_and(|kills| kills != "0"),
    })
}

/// What became of a unit that doesn't run. Without an ending, the session was stopped or
/// never started, or what held its terminal failed.
fn ended(unit: &Shown, ending: Option<Ending>) -> Result<Run, UnitsError> {
    if let Some(Ending {
        at,
        code,
        out_of_memory,
    }) = ending
    {
        let why = match code {
            0 | TERMINATED => return Ok(Run::Stopped),
            KILLED if out_of_memory => Why::OutOfMemory,
            code => Why::ExitCode(code),
        };
        return Ok(Run::Failed { at, why });
    }
    let why = match (unit.get("ActiveState"), unit.get("Result")) {
        // It was asked to stop, and killed because it didn't.
        ("failed", "timeout") => return Ok(Run::Stopped),
        ("failed", "oom-kill") => Why::OutOfMemory,
        ("failed", result) => Why::Lost(result.to_owned()),
        _ => return Ok(Run::Stopped),
    };
    let at = unit.time("StateChangeTimestamp")?;
    Ok(Run::Failed { at, why })
}

/// What the processes in a control group use. Nothing if it is gone: its unit ended
/// between two looks.
fn usage(control_group: &str) -> Result<Usage, UnitsError> {
    let read = |file: &str| {
        let path = format!("{CGROUPS}{control_group}/{file}");
        let text = unless_gone(fs::read_to_string(&path));
        text.map_err(|e| UnitsError(format!("cannot read {path}: {e}")))
    };
    Ok(Usage {
        memory: anon(&read("memory.stat")?),
        processes: read("cgroup.procs")?.lines().count(),
    })
}

/// What processes asked for. The files they read are in memory too, but that is only a
/// cache.
fn anon(memory_stat: &str) -> Bytes {
    let anon = memory_stat.lines().find_map(|l| l.strip_prefix("anon "));
    Bytes(anon.and_then(|bytes| bytes.parse().ok()).unwrap_or(0))
}

fn unless_gone(text: io::Result<String>) -> io::Result<String> {
    /// The control group was removed while its file was open.
    const ENODEV: i32 = 19;
    match text {
        Err(e) if e.raw_os_error() == Some(ENODEV) => Ok(String::new()),
        text => Ok(unless_missing(text)?.unwrap_or_default()),
    }
}

fn unless_missing<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(seconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(seconds, 0).unwrap()
    }

    fn programs() -> Programs {
        Programs {
            dtach: "/nix/dtach".into(),
            devenv: "/nix/devenv".into(),
            systemd_run: "/usr/bin/systemd-run".into(),
            systemctl: "/usr/bin/systemctl".into(),
        }
    }

    fn unit_args(name: &str, dir: &str, claude: &[String]) -> Vec<String> {
        let instance = Instance::new(Path::new("/data"), Path::new("/run/user/1000"));
        let repo = Repo {
            name: name.parse().unwrap(),
            dir: dir.into(),
            memory: Bytes::gb(16),
        };
        let shell = Path::new("/bin/zsh");
        unit(&instance, &programs(), &repo, shell, claude)
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect()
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
        let prompt = "$(reboot) `reboot` 'x' \"y\" %h".to_owned();
        let args = unit_args("a; reboot", "/p/$HOME; reboot", &["claude".into(), prompt]);
        let command = args.iter().position(|a| a == "--").unwrap() + 1;
        let command: Vec<_> = args[command..].iter().map(String::as_str).collect();
        let [dtach, n, socket, z, shell, l, c, script, ending, rest @ ..] = &command[..] else {
            panic!("{command:?}");
        };
        assert_eq!([dtach, n, z], [&"/nix/dtach", &"-N", &"-z"]);
        assert_eq!([shell, l, c, script], [&"/bin/zsh", &"-l", &"-c", &SESSION]);
        assert!(socket.ends_with(r"/a\x3b\x20reboot.sock"), "{socket}");
        assert!(ending.ends_with(r"/a\x3b\x20reboot.ended"), "{ending}");
        assert_eq!(
            rest,
            [
                "/nix/devenv",
                "shell",
                "--",
                "claude",
                "$(reboot) `reboot` 'x' \"y\" %h"
            ]
        );
    }

    #[test]
    fn a_new_conversation_gets_a_prompt_and_the_latest_one_goes_on() {
        assert_eq!(
            claude(Conversation::Latest, true),
            ["claude", "--permission-mode", "auto", "--continue"]
        );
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
        let missing = Programs::find(&path).unwrap_err();
        assert_eq!(
            missing.to_string(),
            "cannot start sessions: dtach is not on the PATH of the ludwig daemon"
        );
        program(&second, "dtach");
        let found = Programs::find(&path).unwrap();
        assert_eq!(found.dtach, second.join("dtach"));
    }

    const SHOWN: &str = "\
Id=ludwig-1-a.service
ActiveState=active
ActiveEnterTimestamp=@1797861326
StateChangeTimestamp=@1797861327
Result=success
ControlGroup=/user.slice/a=b

Id=ludwig-1-b.service
ActiveState=inactive
ActiveEnterTimestamp=
Result=success
";

    #[test]
    fn units_are_read_from_systemctl() {
        let shown = parse_shown(SHOWN);
        let [a, b] = &shown[..] else {
            panic!("{}", shown.len());
        };
        assert_eq!(a.get("Id"), "ludwig-1-a.service");
        assert_eq!(a.get("ControlGroup"), "/user.slice/a=b");
        assert_eq!(a.started().unwrap(), time(1_797_861_326));
        assert!(a.is_running());
        assert!(!b.is_running());
        assert!(b.started().is_err());
        for (state, running) in [("activating", true), ("deactivating", true)] {
            let shown = Shown([("ActiveState", state)].into());
            assert_eq!(shown.is_running(), running, "{state}");
        }
    }

    #[test]
    fn an_ending_says_how_the_session_went() {
        let events = |kills| format!("low 0\nmax 9\noom 1\noom_kill {kills}\n");
        let run = |code, kills| {
            let ending = parse_ending(&format!("{code}\n{}", events(kills)), time(5));
            ended(&Shown(HashMap::new()), Some(ending.unwrap())).unwrap()
        };
        let failed = |why| Run::Failed { at: time(5), why };
        assert_eq!(run(0, 0), Run::Stopped);
        assert_eq!(run(0, 3), Run::Stopped, "a compiler was killed, not it");
        assert_eq!(run(143, 0), Run::Stopped);
        assert_eq!(run(7, 0), failed(Why::ExitCode(7)));
        assert_eq!(run(1, 3), failed(Why::ExitCode(1)));
        assert_eq!(run(137, 1), failed(Why::OutOfMemory));
        assert_eq!(run(137, 0), failed(Why::ExitCode(137)));
        for text in ["", "x\n", "300\n"] {
            assert!(parse_ending(text, time(5)).is_err());
        }
    }

    #[test]
    fn without_an_ending_systemd_knows() {
        let run = |state, result| {
            let unit = [
                ("ActiveState", state),
                ("Result", result),
                ("StateChangeTimestamp", "@5"),
            ];
            ended(&Shown(unit.into()), None).unwrap()
        };
        let failed = |why| Run::Failed { at: time(5), why };
        assert_eq!(run("inactive", "success"), Run::Stopped);
        assert_eq!(run("failed", "timeout"), Run::Stopped);
        assert_eq!(run("failed", "oom-kill"), failed(Why::OutOfMemory));
        let lost = Why::Lost("signal".into());
        assert_eq!(run("failed", "signal"), failed(lost));
    }

    #[test]
    fn only_memory_that_was_asked_for_counts() {
        let stat = "anon 1048576\nfile 999999999\nanon_thp 5\n";
        assert_eq!(anon(stat), Bytes(1 << 20));
        assert_eq!(anon(""), Bytes(0));
    }

    #[test]
    fn a_control_group_that_is_gone_uses_nothing() {
        assert_eq!(usage("/no/such/group"), Ok(Usage::default()));
    }

    #[test]
    fn the_terminals_place_is_private_and_emptied() {
        let root = tempfile::tempdir().unwrap();
        let instance = Instance::new(Path::new("/data"), root.path());
        let units = SystemdUnits::new(programs(), instance.clone()).unwrap();
        let repo: RepoName = "utsikt".parse().unwrap();
        units.prepare(&repo).unwrap();
        fs::write(instance.ending(&repo), "7\n").unwrap();
        fs::write(instance.terminal(&repo), "").unwrap();
        units.prepare(&repo).unwrap();
        assert_eq!(read_ending(&instance.ending(&repo)).unwrap(), None);
        assert!(!instance.terminal(&repo).exists());
        assert_eq!(fs::read_link(instance.dtach()).unwrap(), programs().dtach);
        let mode = fs::metadata(instance.terminals()).unwrap().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn a_socket_path_that_is_too_long_is_refused_before_anything_runs() {
        let deep = PathBuf::from("/x").join("d".repeat(MAX_SOCKET_PATH));
        let instance = Instance::new(Path::new("/data"), &deep);
        let units = SystemdUnits::new(programs(), instance).unwrap();
        let repo = Repo {
            name: "utsikt".parse().unwrap(),
            dir: "/".into(),
            memory: Bytes::gb(8),
        };
        let error = units.start(&repo, Conversation::New).unwrap_err();
        assert!(error.0.ends_with("is too long for a socket"), "{error}");
    }
}
