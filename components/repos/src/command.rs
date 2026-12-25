//! The commands that a repo's session may ask Ludwig to run with a secret. Nothing else
//! runs: the operator lists each program and its arguments, and a session only fills the
//! slots that he typed, each value one argument of its own and never a flag.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use checkouts::{Branch, RepoPath};
use secrets::{ProjectId, SecretId};
use serde::{Deserialize, Deserializer, de::Error as _};
use serde_json::Value;

/// How long a command may run when the list doesn't say, and at most.
const DEFAULT_TIMEOUT: u64 = 60;
const MAX_TIMEOUT: u64 = 600;

/// The variables that the box sets itself or takes out, or that change what a program
/// loads or runs.
const RESERVED: [&str; 10] = [
    "PATH",
    "HOME",
    "LANG",
    "BASH_ENV",
    "ENV",
    "TOFU_STATE",
    "PWD",
    "OLDPWD",
    "SHLVL",
    "_",
];

/// What a session names a command by: lowercase letters, digits and dashes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct CommandName(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is no command name: write lowercase letters, digits and dashes, not first a dash")]
pub struct BadCommandName(String);

impl TryFrom<String> for CommandName {
    type Error = BadCommandName;

    fn try_from(name: String) -> Result<Self, BadCommandName> {
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        match (1..=64).contains(&name.len()) && !name.starts_with('-') && name.chars().all(plain) {
            true => Ok(Self(name)),
            false => Err(BadCommandName(name)),
        }
    }
}

impl FromStr for CommandName {
    type Err = BadCommandName;

    fn from_str(name: &str) -> Result<Self, BadCommandName> {
        name.to_owned().try_into()
    }
}

impl fmt::Display for CommandName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The environment variable that the secret goes in.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct EnvName(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BadEnvName {
    #[error("{0:?} is no variable: write capital letters, digits and _, first a letter")]
    Shape(String),
    #[error("{0:?} is no variable: letters, digits and _, not first a digit")]
    KeyShape(String),
    #[error("{0} is not for a secret: Ludwig sets it, or it changes what a program runs")]
    Reserved(String),
}

impl TryFrom<String> for EnvName {
    type Error = BadEnvName;

    fn try_from(name: String) -> Result<Self, BadEnvName> {
        let mut chars = name.chars();
        let first = chars.next().is_some_and(|c| c.is_ascii_uppercase());
        let rest = chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if !(first && rest && name.len() <= 128) {
            return Err(BadEnvName::Shape(name));
        }
        Self::unreserved(name)
    }
}

impl FromStr for EnvName {
    type Err = BadEnvName;

    fn from_str(name: &str) -> Result<Self, BadEnvName> {
        name.to_owned().try_into()
    }
}

impl EnvName {
    /// The variable that a key of a secret project names, as `bws run` takes it: lowercase
    /// too, as in `TF_VAR_password`, and `_` first.
    pub fn of_key(key: &str) -> Result<Self, BadEnvName> {
        let mut chars = key.chars();
        let first = chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
        let rest = chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !(first && rest && key.len() <= 128) {
            return Err(BadEnvName::KeyShape(key.to_owned()));
        }
        Self::unreserved(key.to_owned())
    }

    fn unreserved(name: String) -> Result<Self, BadEnvName> {
        match RESERVED.contains(&&*name) || name.starts_with("LD_") {
            true => Err(BadEnvName::Reserved(name)),
            false => Ok(Self(name)),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for EnvName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One argument of a command, as the list has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arg {
    /// Given as it is.
    Fixed(String),
    /// Filled with one value of the session's.
    Slot { label: String, kind: SlotKind },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotKind {
    /// 1 to 19 digits.
    Number,
    /// One of these, as they are written.
    Choice(Vec<String>),
}

impl fmt::Display for SlotKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number => f.write_str("a number"),
            Self::Choice(_) => f.write_str("a choice"),
        }
    }
}

/// What secrets a command gets, and in which variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Injected {
    /// One secret, in the variable that the list names.
    One { secret: SecretId, env: EnvName },
    /// Every secret of a project, each in the variable that its key names, as `bws run`
    /// does.
    Project(ProjectId),
}

/// The paths of a branch that a command runs on, as they are committed: its working
/// directory, read-only. And whether it keeps state from one run to the next, in the
/// repo's state directory, which `$TOFU_STATE` names in its box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    branch: Branch,
    paths: Vec<RepoPath>,
    state: bool,
}

impl Checkout {
    /// At least one path, each once.
    pub fn new(branch: Branch, paths: Vec<RepoPath>) -> Result<Self, String> {
        if paths.is_empty() {
            return Err("checkout: paths is empty: list what the command needs".into());
        }
        let mut seen = paths.clone();
        seen.sort();
        if let Some(twice) = seen.windows(2).find(|pair| pair[0] == pair[1]) {
            return Err(format!("checkout: {} is listed twice", twice[0]));
        }
        Ok(Self {
            branch,
            paths,
            state: false,
        })
    }

    /// The same, keeping state in the repo's state directory.
    pub fn keeping_state(self) -> Self {
        Self {
            state: true,
            ..self
        }
    }

    /// Whether it keeps state in the repo's state directory, which its commands share.
    pub fn keeps_state(&self) -> bool {
        self.state
    }

    pub fn branch(&self) -> &Branch {
        &self.branch
    }

    pub fn paths(&self) -> &[RepoPath] {
        &self.paths
    }
}

/// A command that a repo may run, with the secrets that it gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    program: PathBuf,
    args: Vec<Arg>,
    injected: Injected,
    standing: bool,
    timeout: Duration,
    checkout: Option<Checkout>,
    /// The other programs that it runs, each where it is run from.
    tools: Vec<PathBuf>,
}

impl Command {
    /// Where the program really is, found on the daemon's PATH when the list was read.
    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn args(&self) -> &[Arg] {
        &self.args
    }

    /// The secrets that it gets, from the repo's Secrets Manager.
    pub fn injected(&self) -> &Injected {
        &self.injected
    }

    /// The paths of a branch that it runs on, if any.
    pub fn checkout(&self) -> Option<&Checkout> {
        self.checkout.as_ref()
    }

    /// The other programs that it runs, each where it is run from: their directories
    /// are its `PATH`, after its own program's.
    pub fn tools(&self) -> &[PathBuf] {
        &self.tools
    }

    /// Runs without the operator saying yes each time.
    pub fn standing(&self) -> bool {
        self.standing
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// A command as if the list had it, for other crates' tests: with the `test-support`
    /// feature only, so no daemon makes one past the checks of [`resolve`].
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_tests(
        program: impl Into<PathBuf>,
        args: Vec<Arg>,
        secret: SecretId,
        env: EnvName,
        standing: bool,
        timeout: Duration,
    ) -> Self {
        Self {
            program: program.into(),
            args,
            injected: Injected::One { secret, env },
            standing,
            timeout,
            checkout: None,
            tools: Vec::new(),
        }
    }

    /// The same, on these paths of a branch, for other crates' tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn on_checkout(mut self, checkout: Checkout) -> Self {
        self.checkout = Some(checkout);
        self
    }

    /// The same, with every secret of a project, and these tools, for other crates' tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_project(mut self, project: ProjectId, tools: Vec<PathBuf>) -> Self {
        self.injected = Injected::Project(project);
        self.tools = tools;
        self
    }

    /// The arguments with the session's values in the slots: one value for each slot, in
    /// order.
    pub fn bind(&self, values: Vec<String>) -> Result<Argv, BadArgs> {
        let slots = self
            .args
            .iter()
            .filter(|arg| matches!(arg, Arg::Slot { .. }));
        let wanted = slots.count();
        if values.len() != wanted {
            let given = values.len();
            return Err(BadArgs::Count { wanted, given });
        }
        let mut values = values.into_iter();
        let args = self.args.iter().map(|arg| match arg {
            Arg::Fixed(fixed) => Ok(fixed.clone()),
            Arg::Slot { label, kind } => {
                let value = values.next().unwrap_or_default();
                let bad = |why| BadArgs::Value {
                    label: label.clone(),
                    kind: kind.to_string(),
                    why,
                };
                fits(&value, kind).map_err(bad).map(|()| value)
            }
        });
        Ok(Argv {
            program: self.program.clone(),
            args: args.collect::<Result<_, _>>()?,
        })
    }
}

/// Why a value is no value for its slot.
fn fits(value: &str, kind: &SlotKind) -> Result<(), BadValue> {
    if value.starts_with('-') {
        return Err(BadValue::Flag);
    }
    if value.contains(['\0', '\n', '\r', '=']) {
        return Err(BadValue::Character);
    }
    match kind {
        SlotKind::Number if (1..=19).contains(&value.len()) => {
            match value.bytes().all(|b| b.is_ascii_digit()) {
                true => Ok(()),
                false => Err(BadValue::Number),
            }
        }
        SlotKind::Number => Err(BadValue::Number),
        SlotKind::Choice(choices) => match choices.iter().any(|choice| choice == value) {
            true => Ok(()),
            false => Err(BadValue::Choice),
        },
    }
}

/// A command with its values: what runs, exactly. Only [`Command::bind`] makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argv {
    program: PathBuf,
    args: Vec<String>,
}

impl Argv {
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// Without the program.
    pub fn args(&self) -> &[String] {
        &self.args
    }
}

/// Why the values don't fit the command. It doesn't repeat them.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BadArgs {
    #[error("the command takes {wanted} values, not {given}")]
    Count { wanted: usize, given: usize },
    #[error("the value for {label}, {kind}, {why}")]
    Value {
        label: String,
        kind: String,
        why: BadValue,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BadValue {
    #[error("starts with -, as a flag would")]
    Flag,
    #[error("holds a NUL, a line break or =")]
    Character,
    #[error("is not 1 to 19 digits")]
    Number,
    #[error("is not one of the choices")]
    Choice,
}

/// Where programs and directories really are: the daemon's PATH and files, or a twin.
pub(crate) trait Lookup {
    /// The program that `name` finds on PATH, where PATH has it and where it really is,
    /// links resolved.
    fn program(&self, name: &str) -> Option<Found>;
    /// The real path of `dir`, links resolved, if it is there.
    fn real(&self, dir: &Path) -> Option<PathBuf>;
}

pub(crate) struct Found {
    pub written: PathBuf,
    /// Where it is run from: the first place on the way to `real` that can't change, so
    /// that a program that is more than one, as coreutils is, knows which by its name.
    /// `None` if there is none: an errand's box couldn't see it.
    pub kept: Option<PathBuf>,
    pub real: PathBuf,
}

/// The daemon's own.
pub(crate) struct OnPath<'a>(pub &'a std::ffi::OsStr);

impl Lookup for OnPath<'_> {
    fn program(&self, name: &str) -> Option<Found> {
        let written = program::on_path(name, self.0)?;
        let real = written.canonicalize().ok()?;
        let kept = program::unchanging(&written);
        Some(Found {
            written,
            kept,
            real,
        })
    }

    fn real(&self, dir: &Path) -> Option<PathBuf> {
        dir.canonicalize().ok()
    }
}

/// As the list has it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CommandEntry {
    program: String,
    #[serde(default)]
    args: Vec<ArgEntry>,
    secret: Option<SecretId>,
    env: Option<EnvName>,
    secrets: Option<ProjectEntry>,
    #[serde(default)]
    standing: bool,
    timeout: Option<u64>,
    checkout: Option<CheckoutEntry>,
    #[serde(default)]
    state: bool,
    #[serde(default)]
    tools: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectEntry {
    project: ProjectId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckoutEntry {
    branch: Branch,
    paths: Vec<RepoPath>,
}

/// A string, `{"number": label}` or `{"choice": [..]}`.
struct ArgEntry(Arg);

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum SlotEntry {
    Number(String),
    Choice(Vec<String>),
}

impl<'de> Deserialize<'de> for ArgEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let arg = match Value::deserialize(deserializer)? {
            Value::String(fixed) => Ok(Arg::Fixed(fixed)),
            slot => SlotEntry::deserialize(slot).map(|slot| match slot {
                SlotEntry::Number(label) => Arg::Slot {
                    label,
                    kind: SlotKind::Number,
                },
                SlotEntry::Choice(choices) => Arg::Slot {
                    label: choices.join("|"),
                    kind: SlotKind::Choice(choices),
                },
            }),
        };
        arg.map(Self).map_err(D::Error::custom)
    }
}

/// The commands as they run: each program found, and none of them where a session can
/// write. `guarded` are the directories of the list, as it has them.
pub(crate) fn resolve(
    entries: BTreeMap<CommandName, CommandEntry>,
    lookup: &impl Lookup,
    guarded: &[PathBuf],
) -> Result<BTreeMap<CommandName, Command>, String> {
    let guarded: Vec<PathBuf> = guarded
        .iter()
        .flat_map(|dir| [Some(dir.clone()), lookup.real(dir)])
        .flatten()
        .collect();
    let commands = entries.into_iter().map(|(name, entry)| {
        let command = command(entry, lookup, &guarded);
        command
            .map(|command| (name.clone(), command))
            .map_err(|why| format!("commands: {name}: {why}"))
    });
    commands.collect()
}

fn command(
    entry: CommandEntry,
    lookup: &impl Lookup,
    guarded: &[PathBuf],
) -> Result<Command, String> {
    let CommandEntry {
        program,
        args,
        secret,
        env,
        secrets,
        standing,
        timeout,
        checkout,
        state,
        tools,
    } = entry;
    let program = found(&program, lookup, guarded)?;
    let args: Vec<Arg> = args.into_iter().map(|ArgEntry(arg)| arg).collect();
    args.iter().try_for_each(check)?;
    let timeout = timeout.unwrap_or(DEFAULT_TIMEOUT);
    if !(1..=MAX_TIMEOUT).contains(&timeout) {
        return Err(format!("timeout is 1 to {MAX_TIMEOUT} seconds"));
    }
    let injected = match (secret, env, secrets) {
        (Some(secret), Some(env), None) => Injected::One { secret, env },
        (None, None, Some(ProjectEntry { project })) => Injected::Project(project),
        (_, _, Some(_)) => {
            return Err("give either secret and env, or secrets, not both".into());
        }
        _ => return Err("give secret and env, or secrets with a project".into()),
    };
    let checkout = checkout
        .map(|CheckoutEntry { branch, paths }| Checkout::new(branch, paths))
        .transpose()?;
    let checkout = match (checkout, state) {
        (Some(checkout), true) => Some(checkout.keeping_state()),
        (None, true) => return Err("state is kept for infra work, so give checkout too".into()),
        (checkout, false) => checkout,
    };
    let tools = tools
        .iter()
        .map(|tool| found(tool, lookup, guarded).map_err(|why| format!("tools: {why}")));
    Ok(Command {
        program,
        args,
        injected,
        standing,
        timeout: Duration::from_secs(timeout),
        checkout,
        tools: tools.collect::<Result<_, _>>()?,
    })
}

/// Where a program that the list names is run from: found on the daemon's PATH, nowhere a
/// session can change it, and where a command's box sees it.
fn found(program: &str, lookup: &impl Lookup, guarded: &[PathBuf]) -> Result<PathBuf, String> {
    let named = !program.is_empty() && !program.contains(['/', '\0']) && program != "..";
    if !named || program == "." {
        return Err(format!(
            "{program:?} is no program: give its name, to find on PATH"
        ));
    }
    let found = lookup.program(program);
    let Found {
        written,
        kept,
        real,
    } = found.ok_or_else(|| format!("{program} is not on the PATH of the ludwig daemon"))?;
    for path in [&written, &real].into_iter().chain(&kept) {
        if let Some(dir) = guarded.iter().find(|dir| path.starts_with(dir)) {
            let (path, dir) = (path.display(), dir.display());
            return Err(format!(
                "{program} is {path}, in {dir}, where a session can change it"
            ));
        }
    }
    kept.ok_or_else(|| {
        let (real, fixed) = (real.display(), program::FIXED.join(" or "));
        format!("{program} is {real}, outside {fixed}, which is all that a command's box sees")
    })
}

/// Why an argument can't be given, or its slot never filled.
fn check(arg: &Arg) -> Result<(), String> {
    let Arg::Slot { label, kind } = arg else {
        return match arg {
            Arg::Fixed(fixed) if fixed.contains('\0') => Err("an argument holds a NUL".into()),
            _ => Ok(()),
        };
    };
    match kind {
        // A choice's label is its choices.
        SlotKind::Number if label.is_empty() || label.contains(char::is_control) => {
            Err(format!("{label:?} is no label: name the slot on one line"))
        }
        SlotKind::Number => Ok(()),
        SlotKind::Choice(choices) if choices.is_empty() => {
            Err("a choice has nothing to choose".into())
        }
        SlotKind::Choice(choices) => {
            let never = |choice: &&String| {
                choice.is_empty()
                    || choice.contains(char::is_control)
                    || fits(choice, kind).is_err()
            };
            match choices.iter().find(never) {
                Some(choice) => Err(format!(
                    "{choice:?} can't be chosen: no session could give it"
                )),
                None => Ok(()),
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Programs where the test says, and links that lead from one directory to another.
    #[derive(Default)]
    pub(crate) struct Twin {
        programs: Vec<(&'static str, PathBuf, PathBuf)>,
        links: Vec<(PathBuf, PathBuf)>,
    }

    impl Twin {
        pub(crate) fn with(self, name: &'static str, real: &str) -> Self {
            self.with_at(name, real, real)
        }

        /// Found on PATH at `written`, which leads to `real`.
        pub(crate) fn with_at(mut self, name: &'static str, written: &str, real: &str) -> Self {
            self.programs.push((name, written.into(), real.into()));
            self
        }

        pub(crate) fn link(mut self, from: &str, to: &str) -> Self {
            self.links.push((from.into(), to.into()));
            self
        }
    }

    impl Lookup for Twin {
        fn program(&self, name: &str) -> Option<Found> {
            let found = self.programs.iter().find(|(n, ..)| *n == name);
            found.map(|(_, written, real)| Found {
                kept: program::FIXED
                    .iter()
                    .any(|fixed| real.starts_with(fixed))
                    .then(|| real.clone()),
                written: written.clone(),
                real: real.clone(),
            })
        }

        fn real(&self, dir: &Path) -> Option<PathBuf> {
            let link = self.links.iter().find(|(from, _)| dir.starts_with(from));
            Some(match link {
                Some((from, to)) => match dir.strip_prefix(from).unwrap() {
                    rest if rest.as_os_str().is_empty() => to.clone(),
                    rest => to.join(rest),
                },
                None => dir.to_owned(),
            })
        }
    }

    fn gh() -> Command {
        let args = vec![
            Arg::Fixed("run".into()),
            Arg::Fixed("view".into()),
            Arg::Slot {
                label: "run".into(),
                kind: SlotKind::Number,
            },
            Arg::Slot {
                label: "log|log-failed".into(),
                kind: SlotKind::Choice(vec!["log".into(), "log-failed".into()]),
            },
        ];
        let secret = "s1".parse().unwrap();
        let env = "GH_TOKEN".parse().unwrap();
        let program = "/nix/store/x-gh/bin/gh";
        Command::for_tests(program, args, secret, env, false, Duration::from_secs(60))
    }

    fn values(values: &[&str]) -> Vec<String> {
        values.iter().map(|&v| v.to_owned()).collect()
    }

    #[test]
    fn values_fill_the_slots_in_order() {
        let argv = gh().bind(values(&["12345", "log-failed"])).unwrap();
        assert_eq!(argv.program(), Path::new("/nix/store/x-gh/bin/gh"));
        assert_eq!(argv.args(), ["run", "view", "12345", "log-failed"]);
    }

    #[test]
    fn one_value_for_each_slot() {
        for given in [&[][..], &["1"], &["1", "log", "log"]] {
            let wanted = 2;
            let error = gh().bind(values(given)).unwrap_err();
            let given = given.len();
            assert_eq!(error, BadArgs::Count { wanted, given });
        }
        assert_eq!(
            BadArgs::Count {
                wanted: 2,
                given: 0
            }
            .to_string(),
            "the command takes 2 values, not 0"
        );
    }

    #[test]
    fn a_value_that_does_not_fit_names_its_slot() {
        for (run, choice, label, why) in [
            ("-1", "log", "run", BadValue::Flag),
            ("1", "-log", "log|log-failed", BadValue::Flag),
            ("--jq=.", "log", "run", BadValue::Flag),
            ("", "log", "run", BadValue::Number),
            ("12a", "log", "run", BadValue::Number),
            ("１２", "log", "run", BadValue::Number),
            ("12345678901234567890", "log", "run", BadValue::Number),
            ("1", "logs", "log|log-failed", BadValue::Choice),
            ("1", "LOG", "log|log-failed", BadValue::Choice),
            ("1\n2", "log", "run", BadValue::Character),
            ("1", "log\n", "log|log-failed", BadValue::Character),
            ("1", "a=b", "log|log-failed", BadValue::Character),
            ("1\0", "log", "run", BadValue::Character),
        ] {
            let error = gh().bind(values(&[run, choice])).unwrap_err();
            let BadArgs::Value {
                label: l, why: w, ..
            } = &error
            else {
                panic!("{error:?}");
            };
            assert_eq!((&**l, *w), (label, why), "{run:?} {choice:?}");
        }
        let error = gh().bind(values(&["x", "log"])).unwrap_err().to_string();
        assert_eq!(error, "the value for run, a number, is not 1 to 19 digits");
        let error = gh().bind(values(&["1", "y"])).unwrap_err().to_string();
        assert_eq!(
            error,
            "the value for log|log-failed, a choice, is not one of the choices"
        );
        assert!(gh().bind(values(&["1234567890123456789", "log"])).is_ok());
    }

    #[test]
    fn a_command_name_is_plain() {
        for good in ["gh-runs", "ci2", "a", "2fa"] {
            assert!(good.parse::<CommandName>().is_ok(), "{good}");
        }
        for bad in [
            "",
            "-x",
            "Gh",
            "gh_runs",
            "gh runs",
            "gh.runs",
            "ö",
            &"a".repeat(65),
        ] {
            assert!(bad.parse::<CommandName>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_secret_does_not_go_where_it_changes_what_runs() {
        for good in ["GH_TOKEN", "A", "X9_"] {
            assert_eq!(good.parse::<EnvName>().unwrap().as_str(), good);
        }
        for shape in ["", "gh_token", "_X", "9X", "GH-TOKEN", "GH TOKEN", "GH=1"] {
            let error = shape.parse::<EnvName>().unwrap_err();
            assert_eq!(error, BadEnvName::Shape(shape.into()));
        }
        for reserved in [
            "PATH",
            "HOME",
            "LANG",
            "BASH_ENV",
            "ENV",
            "LD_PRELOAD",
            "LD_",
            "TOFU_STATE",
            "PWD",
            "OLDPWD",
            "SHLVL",
        ] {
            let error = reserved.parse::<EnvName>().unwrap_err();
            assert_eq!(error, BadEnvName::Reserved(reserved.into()));
            let error = EnvName::of_key(reserved).unwrap_err();
            assert_eq!(error, BadEnvName::Reserved(reserved.into()));
        }
    }

    #[test]
    fn a_projects_key_may_be_lowercase_as_bws_run_takes_it() {
        for good in ["TF_VAR_password", "_x", "os_password", "A9"] {
            assert_eq!(EnvName::of_key(good).unwrap().as_str(), good);
        }
        // The box takes these out, so a secret in them would never arrive.
        let error = EnvName::of_key("_").unwrap_err();
        assert_eq!(error, BadEnvName::Reserved("_".into()));
        for shape in ["", "9x", "a-b", "a b", "a=1", "ö"] {
            let error = EnvName::of_key(shape).unwrap_err();
            assert_eq!(error, BadEnvName::KeyShape(shape.into()));
        }
    }

    fn entry(json: &str) -> BTreeMap<CommandName, CommandEntry> {
        serde_json::from_str(json).unwrap()
    }

    fn resolved(json: &str, twin: &Twin) -> Result<BTreeMap<CommandName, Command>, String> {
        let guarded = ["/projects/one", "/home/n/given", "/data/ludwig"].map(PathBuf::from);
        resolve(entry(json), twin, &guarded)
    }

    #[test]
    fn a_program_is_found_on_path_where_it_really_is() {
        let twin = Twin::default().with("gh", "/nix/store/x-gh/bin/gh");
        let commands = resolved(
            r#"{ "runs": { "program": "gh", "args": ["run", {"number": "run"}],
                 "secret": "s1", "env": "GH_TOKEN", "standing": true, "timeout": 600 } }"#,
            &twin,
        )
        .unwrap();
        let runs = &commands[&"runs".parse().unwrap()];
        assert_eq!(runs.program(), Path::new("/nix/store/x-gh/bin/gh"));
        assert_eq!(runs.timeout(), Duration::from_secs(600));
        assert!(runs.standing());
        let one = Injected::One {
            secret: "s1".parse().unwrap(),
            env: "GH_TOKEN".parse().unwrap(),
        };
        assert_eq!(runs.injected(), &one);
        assert_eq!(runs.checkout(), None);
        assert!(runs.tools().is_empty());
        assert_eq!(runs.bind(values(&["7"])).unwrap().args(), ["run", "7"]);
    }

    #[test]
    fn a_program_where_a_session_can_write_is_refused() {
        for (twin, why) in [
            (
                Twin::default().with("gh", "/projects/one/bin/gh"),
                "commands: c: gh is /projects/one/bin/gh, in /projects/one, where",
            ),
            (
                Twin::default().with("gh", "/home/n/given/gh"),
                "commands: c: gh is /home/n/given/gh, in /home/n/given, where",
            ),
            (
                Twin::default()
                    .with("gh", "/data/one/gh")
                    .link("/projects/one", "/data/one"),
                "commands: c: gh is /data/one/gh, in /data/one, where",
            ),
            (
                Twin::default().with_at("gh", "/projects/one/bin/gh", "/nix/store/x-gh/bin/gh"),
                "commands: c: gh is /projects/one/bin/gh, in /projects/one, where",
            ),
            (
                Twin::default().with_at("gh", "/data/ludwig/homes/one/bin/gh", "/nix/gh"),
                "commands: c: gh is /data/ludwig/homes/one/bin/gh, in /data/ludwig, where",
            ),
            (
                Twin::default().with_at("gh", "/usr/bin/gh", "/data/ludwig/homes/one/gh"),
                "commands: c: gh is /data/ludwig/homes/one/gh, in /data/ludwig, where",
            ),
            (Twin::default(), "commands: c: gh is not on the PATH"),
        ] {
            let error = resolved(
                r#"{ "c": { "program": "gh", "secret": "s", "env": "T" } }"#,
                &twin,
            )
            .unwrap_err();
            assert!(error.starts_with(why), "{error}");
        }
    }

    #[test]
    fn a_command_that_is_not_quite_right_is_refused() {
        let twin = Twin::default().with("gh", "/nix/store/x-gh/bin/gh");
        for (fields, why) in [
            (r#""program": "./gh""#, "\"./gh\" is no program"),
            (
                r#""program": "/usr/bin/gh""#,
                "\"/usr/bin/gh\" is no program",
            ),
            (r#""program": """#, "\"\" is no program"),
            (r#""program": "gh", "timeout": 0"#, "timeout is 1 to 600"),
            (r#""program": "gh", "timeout": 601"#, "timeout is 1 to 600"),
            (
                r#""program": "gh", "args": [{"choice": []}]"#,
                "a choice has nothing to choose",
            ),
            (
                r#""program": "gh", "args": [{"choice": ["a", "--web"]}]"#,
                "\"--web\" can't be chosen",
            ),
            (
                r#""program": "gh", "args": [{"choice": ["a", "x=y"]}]"#,
                "\"x=y\" can't be chosen",
            ),
            (
                r#""program": "gh", "args": [{"choice": [""]}]"#,
                "\"\" can't be chosen",
            ),
            (
                r#""program": "gh", "args": [{"number": ""}]"#,
                "\"\" is no label",
            ),
            (
                r#""program": "gh", "args": [{"number": "a\nb"}]"#,
                "is no label",
            ),
            (r#""program": "gh", "args": ["a\u0000"]"#, "holds a NUL"),
        ] {
            let json = format!(r#"{{ "c": {{ {fields}, "secret": "s", "env": "T" }} }}"#);
            let error = resolved(&json, &twin).unwrap_err();
            assert!(error.starts_with("commands: c: "), "{error}");
            assert!(error.contains(why), "{error}");
        }
    }

    /// presemble's plan, as the templates' README has it.
    const PLAN: &str = r#"{ "infra-plan": { "program": "just",
        "args": ["infra-plan", {"choice": ["conductor", "alpha", "dns"]}],
        "secrets": {"project": "p-1"}, "standing": true, "timeout": 600,
        "checkout": {"branch": "develop", "paths": ["justfile", "infra"]},
        "state": true, "tools": ["just", "tofu", "ssh"] } }"#;

    fn infra() -> Twin {
        Twin::default()
            .with("just", "/nix/store/x-just/bin/just")
            .with("tofu", "/nix/store/x-tofu/bin/tofu")
            .with("ssh", "/usr/bin/ssh")
    }

    #[test]
    fn infra_work_runs_on_a_branch_with_a_project_and_its_tools() {
        let commands = resolved(PLAN, &infra()).unwrap();
        let plan = &commands[&"infra-plan".parse().unwrap()];
        assert_eq!(plan.injected(), &Injected::Project("p-1".parse().unwrap()));
        let checkout = plan.checkout().unwrap();
        assert_eq!(checkout.branch().to_string(), "develop");
        let paths: Vec<&str> = checkout.paths().iter().map(RepoPath::as_str).collect();
        assert_eq!(paths, ["justfile", "infra"]);
        assert!(checkout.keeps_state());
        let tools = [
            "/nix/store/x-just/bin/just",
            "/nix/store/x-tofu/bin/tofu",
            "/usr/bin/ssh",
        ];
        assert_eq!(plan.tools(), tools.map(PathBuf::from));
        assert!(plan.standing());
    }

    #[test]
    fn infra_work_that_is_not_quite_right_is_refused() {
        let twin = infra().with("gh", "/projects/one/bin/gh");
        let base = r#""program": "just", "secrets": {"project": "p-1"}"#;
        let checkout = r#""checkout": {"branch": "develop", "paths": ["infra"]}"#;
        for (fields, why) in [
            (
                r#""program": "just", "secret": "s", "env": "T", "secrets": {"project": "p"}"#
                    .to_owned(),
                "give either secret and env, or secrets, not both",
            ),
            (
                r#""program": "just", "secret": "s""#.to_owned(),
                "give secret and env, or secrets with a project",
            ),
            (
                r#""program": "just""#.to_owned(),
                "give secret and env, or secrets",
            ),
            (
                format!(r#"{base}, "state": true"#),
                "state is kept for infra work, so give checkout too",
            ),
            (
                format!(r#"{base}, "checkout": {{"branch": "develop", "paths": []}}"#),
                "checkout: paths is empty",
            ),
            (
                format!(r#"{base}, "checkout": {{"branch": "develop", "paths": ["a", "a"]}}"#),
                "checkout: a is listed twice",
            ),
            (
                format!(r#"{base}, "tools": ["tofu", "gh"]"#),
                "tools: gh is /projects/one/bin/gh",
            ),
            (
                format!(r#"{base}, "tools": ["terraform"]"#),
                "tools: terraform is not on the PATH",
            ),
            (
                format!(r#"{base}, "tools": ["/usr/bin/ssh"]"#),
                "tools: \"/usr/bin/ssh\" is no program",
            ),
        ] {
            let json = format!(r#"{{ "c": {{ {fields} }} }}"#);
            let error = resolved(&json, &twin).unwrap_err();
            assert!(error.starts_with("commands: c: "), "{error}");
            assert!(error.contains(why), "{error}");
        }
        // Such entries can't even be read.
        for fields in [
            format!(r#"{base}, "checkout": {{"branch": "-x", "paths": ["a"]}}"#),
            format!(r#"{base}, "checkout": {{"branch": "develop", "paths": ["../a"]}}"#),
            format!(r#"{base}, "checkout": {{"branch": "develop", "paths": [".git/hooks"]}}"#),
            format!(r#"{base}, "checkout": {{"branch": "develop", "paths": ["/etc"]}}"#),
            format!(r#"{base}, "checkout": {{"branch": "develop", "paths": ["a"], "dir": "/"}}"#),
            format!(r#"{base}, {checkout}, "state": "infra/.state""#),
            r#""program": "just", "secrets": {"project": "p q"}"#.to_owned(),
            r#""program": "just", "secrets": {"project": "p", "key": "K"}"#.to_owned(),
        ] {
            let json = format!(r#"{{ "c": {{ {fields} }} }}"#);
            let read: Result<BTreeMap<CommandName, CommandEntry>, _> = serde_json::from_str(&json);
            assert!(read.is_err(), "{fields}");
        }
    }

    #[test]
    fn the_daemon_finds_a_program_by_its_real_path() {
        let root = tempfile::tempdir().unwrap();
        let (bin, store) = (root.path().join("bin"), root.path().join("store"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        let real = store.join("gh");
        std::fs::write(&real, "").unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&real, mode).unwrap();
        std::os::unix::fs::symlink(&real, bin.join("gh")).unwrap();
        let path = std::env::join_paths(["relative".into(), bin.clone()]).unwrap();
        let lookup = OnPath(&path);
        let found = lookup.program("gh").unwrap();
        assert_eq!(found.written, bin.join("gh"));
        assert_eq!(found.real, real.canonicalize().unwrap());
        assert!(lookup.program("gone").is_none());
        assert_eq!(lookup.real(&root.path().join("gone")), None);
    }
}
