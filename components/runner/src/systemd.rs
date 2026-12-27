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
use program::{CallError, Missing, Program, call};
use repos::{Bytes, Repo};
use sandbox::Sandboxes;
use secrets::Secrets;

use crate::group::{groups, processes, usage};
use crate::instance::check_socket_path;
use crate::trace::{FailedUnit, RELAY, SESSION, Trace, UNIT, unless_missing};
use crate::{Conversation, Found, Instance, Run, RunId, TOTAL_MEMORY, Units, UnitsError};

/// How many seconds a session has to end when it is asked to, before it is killed. The
/// page says after 30 that it didn't see a stop happen.
const STOP_TIMEOUT: u32 = 15;

/// How long systemd may take to answer. A start waits until the session's first process
/// runs, and gets more.
const ANSWER_LIMIT: Duration = Duration::from_secs(5);
const START_LIMIT: Duration = Duration::from_secs(30);

/// Set for the unit, and not in the sandbox. A session from before there were sandboxes
/// may still run, and doesn't have it.
const ISOLATED: &str = "LUDWIG_ISOLATED=1";

const LISTED: &str = "--property=Id,ActiveState,Result,InvocationID,MainPID,WorkingDirectory,\
                      MemoryMax,ActiveEnterTimestamp,StateChangeTimestamp,Environment";

/// The programs that the units need, by their full paths: what the daemon finds is not
/// what a session would. Seeing and stopping sessions takes only `systemctl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Programs {
    systemctl: Program,
    systemd_run: Program,
    dtach: Program,
    /// util-linux's, which relays what a session shows, so that the end of it is kept.
    script: Program,
}

impl Programs {
    /// `path` is the daemon's `PATH`.
    pub fn find(path: &OsStr) -> Self {
        let find = |name| Program::find(name, path);
        Self {
            systemctl: find("systemctl"),
            systemd_run: find("systemd-run"),
            dtach: find("dtach"),
            script: find("script"),
        }
    }

    fn missing(&self) -> Option<Missing> {
        let all = [
            &self.systemctl,
            &self.systemd_run,
            &self.dtach,
            &self.script,
        ];
        all.into_iter().find_map(|program| program.path().err())
    }
}

/// Transient units of the operator's systemd, with dtach holding a terminal in each.
pub struct SystemdUnits {
    programs: Programs,
    instance: Instance,
    sandboxes: Sandboxes,
    /// Where the keys come from that sessions use and never read.
    secrets: Box<dyn Secrets>,
    /// Where the operator's systemd listens. The daemon's `XDG_RUNTIME_DIR` may be another.
    bus_dir: PathBuf,
    groups: PathBuf,
}

impl SystemdUnits {
    pub fn new(
        programs: Programs,
        instance: Instance,
        sandboxes: Sandboxes,
        secrets: Box<dyn Secrets>,
    ) -> io::Result<Self> {
        let uid = fs::metadata("/proc/self")?.uid();
        Ok(Self {
            programs,
            bus_dir: format!("/run/user/{uid}").into(),
            groups: groups(uid, &instance),
            instance,
            sandboxes,
            secrets,
        })
    }

    /// Why no session can be started, if that is so.
    pub fn problem(&self) -> Option<String> {
        let tools = self.sandboxes.tools();
        let missing = self.programs.missing().or_else(|| tools.missing())?;
        Some(format!("cannot start sessions: {missing}"))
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

    /// An empty place for the terminal and the trace, with how the run begins, and a
    /// `dtach` to join it with.
    fn prepare(&self, repo: &RepoName, dtach: &Path, conversation: Conversation) -> io::Result<()> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(self.instance.terminals())?;
        let trace = self.trace(repo);
        trace.clear()?;
        trace.begin(conversation)?;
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
                isolated: unit.is_isolated(),
            });
        }
        match processes(&group).map_err(cannot_tell)? {
            0 => {}
            processes => return Ok(Run::LeftBehind { processes }),
        }
        let failed = unit.filter(|unit| unit.get("ActiveState") == "failed");
        let failed = failed.map(|unit| {
            Ok::<_, UnitsError>(FailedUnit {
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

/// How many connections the unix socket at `path` has, as `/proc/net/unix` lists them: each
/// that it accepted has its path, and the state "connected" (03).
fn clients(listed: &str, path: &Path) -> usize {
    let path = path.as_os_str().as_encoded_bytes();
    let connected = listed.lines().skip(1).filter(|line| {
        let fields: Vec<_> = line.splitn(8, ' ').collect();
        let [.., state, _, named] = fields[..] else {
            return false;
        };
        fields.len() == 8 && state == "03" && named.as_bytes() == path
    });
    connected.count()
}

impl Units for SystemdUnits {
    /// A `ludwig join` holds a connection to the dtach of the session's terminal, in the
    /// network namespace of the daemon and the unit.
    fn joined(&self, repo: &RepoName) -> Result<bool, UnitsError> {
        let listed = fs::read_to_string("/proc/net/unix");
        let cannot = |e| UnitsError(format!("cannot tell whether {repo} is joined: {e}"));
        let listed = listed.map_err(cannot)?;
        Ok(clients(&listed, &self.instance.terminal(repo)) > 0)
    }

    fn start(&self, repo: &Repo, conversation: Conversation) -> Result<(), UnitsError> {
        check_socket_path(&self.instance.terminal(&repo.name))?;
        if !repo.dir.is_dir() {
            let dir = repo.dir.display();
            return Err(UnitsError(format!("there is no directory {dir}")));
        }
        // Before anything is made: without them the session would be of no use. Each by
        // its number in repos.json, as an id isn't shown.
        let keys = repo.ssh.iter().zip(1..).map(|(ssh, number)| {
            let fetched = self.secrets.fetch(&repo.name, &ssh.key);
            fetched.map_err(|e| UnitsError(format!("ssh key {number} in repos.json: {e}")))
        });
        let keys = keys.collect::<Result<Vec<_>, _>>()?;
        let dtach = self.programs.dtach.path()?;
        let script = self.programs.script.path()?;
        self.programs.systemd_run.path()?;
        let kickoff = repo.dir.join("KICKOFF.md").exists();
        // Ludwig made it when it opened the repo's own socket, unless that failed.
        self.instance.make_door(&repo.name)?;
        let terminals = self.instance.terminals().display();
        self.prepare(&repo.name, dtach, conversation)
            .map_err(|e| UnitsError(format!("cannot prepare {terminals}: {e}")))?;
        let places = self.instance.places(&repo.name);
        let sandbox = self.sandboxes.prepare(repo, places, keys);
        let sandbox = sandbox.map_err(|e| UnitsError(e.to_string()))?;
        let claude = claude(conversation, kickoff, sandbox.told());
        let mut session = ["/bin/sh", "-c", SESSION].map(OsString::from).to_vec();
        session.push(self.instance.trace(&repo.name).into());
        session.extend([script.into(), RELAY.into()]);
        let enter = [sandbox.devenv(), "shell".as_ref(), "--".as_ref()].map(OsStr::to_owned);
        let claude = claude.into_iter().map(OsString::from);
        session.extend(sandbox.command(enter.into_iter().chain(claude)));
        let args = unit(&self.instance, dtach, repo, session);
        // Only a unit that failed is still there to reset, and if this didn't help, the
        // start below fails and says so.
        let _ = self.systemctl(&["reset-failed", &self.instance.unit(&repo.name)]);
        self.systemctl(&[
            "set-property",
            "--runtime",
            &self.instance.slice(),
            &format!("MemoryMax={}", TOTAL_MEMORY.0),
        ])?;
        let run = || match self.call(&self.programs.systemd_run, &args, START_LIMIT)? {
            Ok(_) => Ok(()),
            Err(e @ CallError::TimedOut { .. }) => {
                let error = format!("{e}, so the session may or may not have started");
                Err(UnitsError(error))
            }
            Err(e) => Err(in_words(e)),
        };
        let give_key = || {
            let given = sandbox.give_key(START_LIMIT);
            given.map_err(|e| UnitsError(e.to_string()))
        };
        let unit = self.instance.unit(&repo.name);
        let stop = || self.systemctl(&["stop", "--no-block", &unit]).map(drop);
        start_then_key(run, give_key, stop)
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

/// Start the unit, and then give the ssh agent in it the key that it waits for, if it has
/// one. A unit whose agent got none is stopped: it would wait, and then fail.
fn start_then_key(
    start: impl FnOnce() -> Result<(), UnitsError>,
    give_key: impl FnOnce() -> Result<(), UnitsError>,
    stop: impl FnOnce() -> Result<(), UnitsError>,
) -> Result<(), UnitsError> {
    start()?;
    let Err(error) = give_key() else {
        return Ok(());
    };
    let error = match stop() {
        Ok(()) => format!("{error}, so the session is stopped"),
        Err(e) => format!("{error}, and the session can't be stopped: {e}"),
    };
    Err(UnitsError(error))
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
        format!("--setenv={ISOLATED}"),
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

/// Claude Code's command line. `sandbox` is what a session must know about where it is.
fn claude(conversation: Conversation, kickoff: bool, sandbox: &str) -> Vec<String> {
    let mut args = vec!["claude", "--permission-mode", "auto"];
    let prompt = match conversation {
        Conversation::New => first_prompt(kickoff),
        Conversation::Latest => {
            args.push("--continue");
            RESUME_PROMPT.to_owned()
        }
    };
    let args = args.into_iter().map(str::to_owned);
    let settings = ["--settings".to_owned(), settings()];
    args.chain(settings)
        .chain([format!("{prompt} {sandbox}")])
        .collect()
}

/// The events whose hooks tell Ludwig what a session in a sandbox does: Claude Code outside
/// can't see into it. Never one that allows or denies a tool, such as PreToolUse or
/// PermissionRequest: Ludwig is never in that path. Stop may make the session go on, when
/// no `ludwig inbox` of its repo listens: `ludwig hook` says when.
const HOOKED: [&str; 8] = [
    "SessionStart",
    "UserPromptSubmit",
    "PostToolUse",
    "Notification",
    "Stop",
    "SubagentStart",
    "SubagentStop",
    "SessionEnd",
];

/// What each hook runs. It exits 0 whatever happens, as a hook that fails may make Claude
/// Code go on or lose the prompt; and only what `ludwig hook` printed, when it succeeded,
/// reaches stdout: never another `ludwig`'s usage.
const HOOK: &str = r#"out=$(ludwig hook) && [ -n "$out" ] && printf '%s\n' "$out"; exit 0"#;

/// Claude Code's settings on the command line, with nothing but the hooks, which come on
/// top of the repo's own: no file of the repo or of the sandbox's home changes.
/// What Ludwig sets for every session: the hooks that report, and no attribution, since no
/// repo's commits or pull requests name Claude (Joakim, message 653). A session's home is its
/// own, so the operator's own settings don't reach it.
fn settings() -> String {
    let hook = serde_json::json!([{
        "hooks": [{"type": "command", "command": HOOK, "timeout": 5}]
    }]);
    let hooks: serde_json::Map<_, _> = HOOKED
        .iter()
        .map(|event| ((*event).to_owned(), hook.clone()))
        .collect();
    let attribution = serde_json::json!({ "commit": "", "pr": "" });
    serde_json::json!({ "hooks": hooks, "attribution": attribution }).to_string()
}

/// What ran in the background ended with the session before this one.
const RESUME_PROMPT: &str = "Ludwig started this session again in the background; the \
    operator can join it in a terminal. Run `ludwig inbox --open` for messages that still \
    need a reply, and start `ludwig inbox` in the background again. Say the issue that you \
    work on again with `ludwig doing --issue N`, for each subagent that works on one with \
    `--agent`. Then go on with what was in progress.";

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

    fn is_isolated(&self) -> bool {
        let mut variables = self.get("Environment").split_whitespace();
        variables.any(|variable| variable == ISOLATED)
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

    #[test]
    fn a_terminal_is_joined_while_its_socket_has_a_connection() {
        let terminal = Path::new("/run/user/1000/ludwig/terminals/my repo");
        let head = "Num       RefCount Protocol Flags    Type St Inode Path\n";
        let listening = "000000009f2baf5c: 00000002 00000000 00010000 0001 01 147221308 /run/user/1000/ludwig/terminals/my repo\n";
        let joined = "000000006e2e287a: 00000003 00000000 00000000 0001 03 147221311 /run/user/1000/ludwig/terminals/my repo\n";
        let other = "000000006e2e287b: 00000003 00000000 00000000 0001 03 147221312 /run/user/1000/ludwig/terminals/other\n";
        let unnamed = "000000006e2e287c: 00000003 00000000 00000000 0001 03 147221313\n";
        assert_eq!(
            clients(&format!("{head}{listening}{other}{unnamed}"), terminal),
            0
        );
        assert_eq!(
            clients(&format!("{head}{listening}{joined}{other}"), terminal),
            1
        );
        assert_eq!(
            clients(joined, terminal),
            0,
            "the first line is the heading"
        );
    }

    #[test]
    fn a_real_socket_with_a_client_is_joined() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("terminal");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let listed = || clients(&fs::read_to_string("/proc/net/unix").unwrap(), &path);
        assert_eq!(listed(), 0);
        let client = std::os::unix::net::UnixStream::connect(&path).unwrap();
        let (accepted, _) = listener.accept().unwrap();
        assert_eq!(listed(), 1);
        drop((client, accepted));
        assert_eq!(listed(), 0);
    }
    use repos::Private;
    use sandbox::Tools;

    fn time(seconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(seconds, 0).unwrap()
    }

    fn units(root: &Path) -> SystemdUnits {
        with_path(root, OsStr::new("/no/such/directory"))
    }

    fn with_path(root: &Path, path: &OsStr) -> SystemdUnits {
        let instance = Instance::new(Path::new("/data"), root);
        let private = Private::new(None, []);
        let sandboxes = Sandboxes::new(Tools::find(path), private, None, "/".into());
        let programs = Programs::find(path);
        let secrets = Box::new(secrets::MemorySecrets::default());
        let mut units = SystemdUnits::new(programs, instance, sandboxes, secrets).unwrap();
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
            read: vec![],
            memory: Bytes::gb(16),
            ssh: vec![],
            color: None,
            commands: Default::default(),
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
        let expected = ["--setenv=TERM=xterm-256color", "--setenv=LUDWIG_ISOLATED=1"];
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
    fn a_session_gets_only_hooks_that_report_and_no_attribution() {
        for conversation in [Conversation::New, Conversation::Latest] {
            let args = claude(conversation, false, "In a box.");
            let at = args.iter().position(|arg| arg == "--settings").unwrap();
            assert_eq!(args[at + 1], settings());
        }
        let settings: serde_json::Value = serde_json::from_str(&settings()).unwrap();
        let settings = settings.as_object().unwrap();
        assert_eq!(
            settings.keys().collect::<Vec<_>>(),
            ["attribution", "hooks"]
        );
        assert_eq!(
            settings["attribution"],
            serde_json::json!({ "commit": "", "pr": "" })
        );
        let events = settings["hooks"].as_object().unwrap();
        let mut expected = HOOKED.to_vec();
        expected.sort_unstable();
        assert_eq!(events.keys().collect::<Vec<_>>(), expected);
        for counted in ["SubagentStart", "SubagentStop"] {
            assert!(events.contains_key(counted), "{counted}");
        }
        for never in ["PreToolUse", "PermissionRequest"] {
            assert!(!events.contains_key(never), "{never}");
        }
        let command = r#"out=$(ludwig hook) && [ -n "$out" ] && printf '%s\n' "$out"; exit 0"#;
        for (event, matchers) in events {
            let expected = serde_json::json!([{
                "hooks": [{"type": "command", "command": command, "timeout": 5}]
            }]);
            assert_eq!(*matchers, expected, "{event}");
        }
    }

    /// What the hook prints and exits with, with this `ludwig` on the PATH.
    fn hook_with(ludwig: &str) -> (String, Option<i32>) {
        let bin = tempfile::tempdir().unwrap();
        let path = bin.path().join("ludwig");
        // Not written by this process: a process that another test starts at that moment
        // would hold the file open, and then it can't be run.
        let script = r#"printf '#!/bin/sh\n%s\n' "$1" > "$2""#;
        let written = Command::new("/bin/sh")
            .args(["-c", script, "sh", ludwig])
            .arg(&path)
            .status()
            .unwrap();
        assert!(written.success());
        let executable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&path, executable).unwrap();
        let ran = Command::new("/bin/sh")
            .args(["-c", HOOK])
            .env("PATH", format!("{}:/usr/bin:/bin", bin.path().display()))
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        (String::from_utf8(ran.stdout).unwrap(), ran.status.code())
    }

    #[test]
    fn a_hook_exits_0_and_prints_only_what_ludwig_hook_printed() {
        let ok = |out: &str| (out.to_owned(), Some(0));
        let usage = "echo 'Usage: ludwig COMMAND'; exit 2";
        assert_eq!(hook_with(usage), ok(""), "a ludwig without hook");
        assert_eq!(
            hook_with("echo 'Run ludwig guide'"),
            ok("Run ludwig guide\n")
        );
        assert_eq!(
            hook_with("cat; exit 0"),
            ok(""),
            "nothing on stdin, nothing out"
        );
        assert_eq!(hook_with("kill -9 $$"), ok(""));
        let missing = Command::new("/bin/sh")
            .args(["-c", HOOK])
            .env("PATH", "/nonexistent")
            .output()
            .unwrap();
        assert_eq!((missing.stdout.len(), missing.status.code()), (0, Some(0)));
    }

    #[test]
    fn every_conversation_gets_a_prompt() {
        for kickoff in [false, true] {
            let args = claude(Conversation::New, kickoff, "In a box.");
            let [_, _, _, settings, _, prompt] = &args[..] else {
                panic!("{args:?}");
            };
            assert_eq!(settings, "--settings");
            for part in ["CLAUDE.md", "ludwig inbox --open", "ludwig say"] {
                assert!(prompt.contains(part), "{part}");
            }
            assert!(prompt.ends_with(" In a box."));
            assert_eq!(prompt.contains("KICKOFF.md"), kickoff);
        }
        let args = claude(Conversation::Latest, true, "In a box.");
        let start = [
            "claude",
            "--permission-mode",
            "auto",
            "--continue",
            "--settings",
        ];
        assert_eq!(args[..5], start);
        assert!(args[6].contains("ludwig inbox --open") && args.len() == 7);
        assert!(args[6].contains("ludwig doing --issue"), "the issue again");
        assert!(args[6].ends_with(" In a box."));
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
        for name in ["systemd-run", "systemctl"] {
            program(&second, name);
        }
        fs::create_dir_all(&first).unwrap();
        fs::write(first.join("dtach"), "not a program").unwrap();
        let path = std::env::join_paths([&first, &second]).unwrap();
        assert_eq!(
            with_path(root.path(), &path).problem().unwrap(),
            "cannot start sessions: dtach is not on the PATH of the ludwig daemon"
        );
        program(&second, "dtach");
        assert_eq!(
            with_path(root.path(), &path).problem().unwrap(),
            "cannot start sessions: script is not on the PATH of the ludwig daemon"
        );
        program(&second, "script");
        assert_eq!(
            with_path(root.path(), &path).problem().unwrap(),
            "cannot start sessions: pasta is not on the PATH of the ludwig daemon"
        );
        for name in ["pasta", "nft", "bwrap", "socat", "nix", "devenv"] {
            program(&second, name);
        }
        assert_eq!(with_path(root.path(), &path).problem(), None);
        let found = Programs::find(&path);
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
Environment=TERM=xterm-256color LUDWIG_ISOLATED=1

Id=ludwig-1-b.service
ActiveState=inactive
ActiveEnterTimestamp=
MemoryMax=infinity
Result=success
Environment=TERM=xterm-256color LUDWIG_STARTING=1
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
        assert!(a.is_isolated() && !b.is_isolated());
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
        units.prepare(&repo, dtach, Conversation::New).unwrap();
        let terminal = units.instance.terminal(&repo);
        fs::write(&terminal, "").unwrap();
        fs::write(terminal.with_extension("ended"), "broken").unwrap();
        assert_ne!(units.run_of(&repo, None), Ok(Run::Stopped));
        units.prepare(&repo, dtach, Conversation::Latest).unwrap();
        assert_eq!(units.run_of(&repo, None), Ok(Run::Stopped));
        assert!(!terminal.exists());
        assert_eq!(fs::read_link(units.instance.dtach()).unwrap(), dtach);
        let mode = fs::metadata(units.instance.terminals()).unwrap().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn the_key_is_given_once_the_unit_runs_and_without_it_the_unit_stops() {
        use std::cell::RefCell;
        let done = RefCell::new(Vec::new());
        let step = |name: &'static str, works: bool| {
            let done = &done;
            move || {
                done.borrow_mut().push(name);
                match works {
                    true => Ok(()),
                    false => Err(UnitsError(format!("{name} failed"))),
                }
            }
        };
        let steps = |start, key, stop| {
            done.borrow_mut().clear();
            let started =
                start_then_key(step("start", start), step("key", key), step("stop", stop));
            let done = done.borrow().clone();
            (started.map_err(|e| e.to_string()), done)
        };
        assert_eq!(steps(true, true, true), (Ok(()), vec!["start", "key"]));
        let not_started = (Err("start failed".into()), vec!["start"]);
        assert_eq!(steps(false, true, true), not_started);
        let stopped = Err("key failed, so the session is stopped".into());
        assert_eq!(
            steps(true, false, true),
            (stopped, vec!["start", "key", "stop"])
        );
        let running = Err("key failed, and the session can't be stopped: stop failed".into());
        assert_eq!(steps(true, false, false).0, running);
    }

    #[test]
    fn what_is_missing_is_said_before_anything_runs() {
        let root = tempfile::tempdir().unwrap();
        let repo = |dir: &str| Repo {
            name: name("utsikt"),
            dir: dir.into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color: None,
            commands: Default::default(),
        };
        let start = |root: &Path, dir| {
            let error = units(root).start(&repo(dir), Conversation::New);
            error.unwrap_err().to_string()
        };
        let keyed = Repo {
            ssh: vec![repos::Ssh {
                key: "be8e0ad8".parse().unwrap(),
                hosts: vec!["admin@stage.local".parse().unwrap()],
                known_hosts: "/k".into(),
            }],
            ..repo("/")
        };
        let error = units(root.path()).start(&keyed, Conversation::New);
        let expected = "ssh key 1 in repos.json: Secrets Manager did not give the secret of \
                        utsikt: it has no such secret";
        assert_eq!(error.unwrap_err().to_string(), expected);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        let deep = PathBuf::from("/x").join("d".repeat(107));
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
