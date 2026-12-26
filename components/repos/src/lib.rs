//! Which repo a directory is in, and the repos that Ludwig starts sessions for. The
//! operator lists those in `repos.json`.

mod bytes;
mod command;
mod name;
mod private;
mod ssh;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use bus::RepoName;
use palette::Color;
use serde::Deserialize;
use serde_json::Value;

use command::{CommandEntry, Lookup, OnPath};

pub use bytes::{BadBytes, Bytes};
pub use checkouts::{Branch, RepoPath};
pub use command::{
    Arg, Argv, BadArgs, BadCommandName, BadEnvName, BadValue, Checkout, Command, CommandName,
    EnvName, Injected, SlotKind,
};
pub use name::{NameError, repo_of};
pub use private::{Private, PrivateError};
pub use ssh::{BadHost, Ssh, SshHost};

/// What a session may use when the list doesn't say.
const DEFAULT_MEMORY: Bytes = Bytes::gb(8);

/// A disk with less free than this is low, when the list doesn't say.
pub const DEFAULT_WARN: Bytes = Bytes::gb(20);

/// A repo that Ludwig can start a session for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub name: RepoName,
    pub dir: PathBuf,
    /// Other directories that its session may read, as the list has them.
    pub read: Vec<PathBuf>,
    /// The most memory that its session may use.
    pub memory: Bytes,
    /// The keys that its session may use, each for hosts of its own; none for no SSH.
    pub ssh: Vec<Ssh>,
    /// The color that the operator wishes for it; another repo may have it first.
    pub color: Option<Color>,
    /// What its session may ask Ludwig to run with a secret; nothing if none.
    pub commands: BTreeMap<CommandName, Command>,
}

/// The operator's list, without the entries that are of no use.
#[derive(Debug, Default)]
pub struct List {
    /// In the order of the file.
    pub repos: Vec<Repo>,
    /// What is wrong with the rest.
    pub problems: Vec<BadEntry>,
    pub disk: DiskSettings,
}

/// How Ludwig watches the disks, the same for each of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskSettings {
    /// A disk with less free than this is low: a problem, and the coordinator is told.
    pub warn: Bytes,
}

impl Default for DiskSettings {
    fn default() -> Self {
        Self { warn: DEFAULT_WARN }
    }
}

/// `"disk": {"warn": "20G"}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiskEntry {
    warn: Option<Bytes>,
}

#[derive(Debug, thiserror::Error)]
pub enum BadEntry {
    /// `number` counts the entries from 1.
    #[error("entry {number}: {why}")]
    Repo { number: usize, why: EntryError },
    /// Anything beside the entries, such as `repo` for `repos`.
    #[error("unknown setting `{0}`")]
    Setting(String),
    /// What the disks are watched by; what the list doesn't say is the default.
    #[error("disk: {0}; the default is used")]
    Disk(String),
}

#[derive(Debug, thiserror::Error)]
pub enum EntryError {
    #[error("{0}")]
    Json(String),
    #[error("{0:?} is neither an absolute path nor one that starts with ~/")]
    NotAbsolute(String),
    #[error("{0:?} starts with ~, but HOME isn't set to an absolute path")]
    NoHome(String),
    #[error("there is no directory {}", .0.display())]
    NoDirectory(PathBuf),
    #[error(transparent)]
    Private(#[from] PrivateError),
    #[error(transparent)]
    Name(#[from] NameError),
    #[error("{0}")]
    Ssh(String),
    #[error("{0}")]
    Command(String),
    #[error("{} leads to {}: list that directory itself", .dir.display(), .real.display())]
    OtherName { dir: PathBuf, real: PathBuf },
    #[error("{} is the repo {name}, and so is {}", .dir.display(), .first.display())]
    SameName {
        name: RepoName,
        dir: PathBuf,
        first: PathBuf,
    },
}

/// Why there is no list at all.
#[derive(Debug, thiserror::Error)]
pub enum ReposError {
    #[error("cannot read it: {0}")]
    Read(io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// Each entry is read by itself, so that a bad one doesn't take the others with it.
#[derive(Deserialize)]
struct File {
    #[serde(default)]
    repos: Vec<Value>,
    disk: Option<Value>,
    #[serde(flatten)]
    unknown: BTreeMap<String, Value>,
}

/// Unknown keys are errors: a setting that does nothing must not look as if it works.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    dir: String,
    #[serde(default)]
    read: Vec<String>,
    memory: Option<Bytes>,
    ssh: Option<ssh::SshEntries>,
    color: Option<Color>,
    #[serde(default)]
    commands: BTreeMap<CommandName, CommandEntry>,
}

/// The operator's list; an empty one if there is no file. `path` is the daemon's `PATH`,
/// where the commands' programs are found, and `data` Ludwig's data, where the sessions'
/// homes are: no program runs from there either.
pub fn read(
    file: &Path,
    home: Option<&Path>,
    private: &Private,
    path: &OsStr,
    data: &Path,
) -> Result<List, ReposError> {
    let allowed = |dir: &Path| Ok(private.resolve(dir).map(drop)?);
    let own = [data.to_owned()];
    match std::fs::read_to_string(file) {
        Ok(text) => parse(&text, home, name_at, allowed, &OnPath(path), &own),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(List::default()),
        Err(e) => Err(ReposError::Read(e)),
    }
}

/// The name that the operator's own path gives the repo. Its sessions speak in that name, so
/// nothing that they can write, such as what git finds in the directory, may decide it.
fn name_at(dir: &Path) -> Result<RepoName, EntryError> {
    if !dir.is_dir() {
        return Err(EntryError::NoDirectory(dir.to_owned()));
    }
    let real = dir
        .canonicalize()
        .map_err(|_| EntryError::NoDirectory(dir.to_owned()))?;
    if real.file_name() != dir.file_name() {
        let dir = dir.to_owned();
        return Err(EntryError::OtherName { dir, real });
    }
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    Ok(name
        .parse()
        .map_err(|_| NameError::NoName(dir.to_owned()))?)
}

/// `name_of` tells which repo a directory is in, `allowed` whether a session may have it,
/// `lookup` where programs and directories really are, and `own` where else a session can
/// write.
fn parse(
    text: &str,
    home: Option<&Path>,
    name_of: impl Fn(&Path) -> Result<RepoName, EntryError>,
    allowed: impl Fn(&Path) -> Result<(), EntryError>,
    lookup: &impl Lookup,
    own: &[PathBuf],
) -> Result<List, ReposError> {
    let File {
        repos,
        disk,
        unknown,
    } = serde_json::from_str(text)?;
    let mut list = List {
        repos: Vec::new(),
        problems: unknown.into_keys().map(BadEntry::Setting).collect(),
        disk: DiskSettings::default(),
    };
    match disk.map(DiskEntry::deserialize).transpose() {
        Ok(entry) => {
            let warn = entry.and_then(|entry| entry.warn);
            list.disk.warn = warn.unwrap_or(DEFAULT_WARN);
        }
        Err(e) => list.problems.push(BadEntry::Disk(e.to_string())),
    }
    let mut guarded = guarded(&repos, home);
    guarded.extend_from_slice(own);
    let places = Places {
        lookup,
        guarded: &guarded,
    };
    for (entry, number) in repos.into_iter().zip(1..) {
        match repo(entry, home, &name_of, &allowed, &places, &list.repos) {
            Ok(repo) => list.repos.push(repo),
            Err(why) => list.problems.push(BadEntry::Repo { number, why }),
        }
    }
    Ok(list)
}

/// Every directory that the list gives a session, from bad entries too: no program may run
/// from where one can write.
fn guarded(entries: &[Value], home: Option<&Path>) -> Vec<PathBuf> {
    let dirs = entries.iter().flat_map(|entry| {
        let read = entry.get("read").and_then(Value::as_array);
        let read = read.into_iter().flatten();
        entry.get("dir").into_iter().chain(read)
    });
    let dirs = dirs.filter_map(Value::as_str);
    dirs.filter_map(|dir| absolute(dir.to_owned(), home).ok())
        .collect()
}

/// Where the commands' programs are found, and where they may not be.
struct Places<'a, L> {
    lookup: &'a L,
    guarded: &'a [PathBuf],
}

fn repo(
    entry: Value,
    home: Option<&Path>,
    name_of: impl Fn(&Path) -> Result<RepoName, EntryError>,
    allowed: impl Fn(&Path) -> Result<(), EntryError>,
    places: &Places<impl Lookup>,
    others: &[Repo],
) -> Result<Repo, EntryError> {
    let named = entry.get("dir").and_then(Value::as_str);
    let named = named.map(|dir| format!("{dir}: ")).unwrap_or_default();
    let entry = Entry::deserialize(entry);
    let entry = entry.map_err(|e| EntryError::Json(format!("{named}{e}")))?;
    let Entry {
        dir,
        read,
        memory,
        ssh,
        color,
        commands,
    } = entry;
    let dir = absolute(dir, home)?;
    let name = name_of(&dir)?;
    allowed(&dir)?;
    let read = read.into_iter().map(|dir| {
        let dir = absolute(dir, home)?;
        allowed(&dir).map(|()| dir)
    });
    let read = read.collect::<Result<_, EntryError>>()?;
    if let Some(first) = others.iter().find(|repo| repo.name == name) {
        let first = first.dir.clone();
        return Err(EntryError::SameName { name, dir, first });
    }
    let memory = memory.unwrap_or(DEFAULT_MEMORY);
    let ssh = match ssh {
        None => Vec::new(),
        Some(ssh::SshEntries(entries)) => {
            ssh::check(&entries).map_err(EntryError::Ssh)?;
            let keys = entries.into_iter().map(|entry| {
                Ok(Ssh {
                    key: entry.key,
                    hosts: entry.hosts,
                    known_hosts: absolute(entry.known_hosts, home)?,
                })
            });
            keys.collect::<Result<_, EntryError>>()?
        }
    };
    let commands = command::resolve(commands, places.lookup, places.guarded);
    let commands = commands.map_err(EntryError::Command)?;
    Ok(Repo {
        name,
        dir,
        read,
        memory,
        ssh,
        color,
        commands,
    })
}

fn absolute(dir: String, home: Option<&Path>) -> Result<PathBuf, EntryError> {
    let in_home = match dir.strip_prefix('~') {
        Some("") => Some(""),
        Some(rest) => rest.strip_prefix('/'),
        None => None,
    };
    match (in_home, home) {
        (Some(rest), Some(home)) => Ok(home.join(rest.trim_start_matches('/'))),
        (Some(_), None) => Err(EntryError::NoHome(dir)),
        (None, _) if Path::new(&dir).is_absolute() => Ok(dir.into()),
        (None, _) => Err(EntryError::NotAbsolute(dir)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use command::tests::Twin;

    /// Every directory is the repo that its last part names.
    fn parse_plain(text: &str) -> Result<List, ReposError> {
        let twin = Twin::default().with("gh", "/nix/store/x-gh/bin/gh");
        parse_with(text, &twin)
    }

    fn parse_with(text: &str, twin: &Twin) -> Result<List, ReposError> {
        let name_of = |dir: &Path| {
            let name = dir.file_name().unwrap().to_str().unwrap();
            Ok(name.parse().unwrap())
        };
        let allowed = |dir: &Path| match dir.ends_with("secret") {
            true => Err(PrivateError::Home(dir.to_owned()).into()),
            false => Ok(()),
        };
        let home = Some(Path::new("/home/nannette"));
        parse(
            text,
            home,
            name_of,
            allowed,
            twin,
            &[PathBuf::from("/data/ludwig")],
        )
    }

    fn repo(name: &str, dir: &str, memory: Bytes) -> Repo {
        Repo {
            name: name.parse().unwrap(),
            dir: dir.into(),
            read: Vec::new(),
            memory,
            ssh: Vec::new(),
            color: None,
            commands: BTreeMap::new(),
        }
    }

    fn problems(list: &List) -> Vec<String> {
        list.problems.iter().map(BadEntry::to_string).collect()
    }

    #[test]
    fn repos_keep_their_order_and_get_the_default_limit() {
        let list = r#"{
            "repos": [
                { "dir": "~/projects/utsikt" },
                { "dir": "/srv/mdma", "memory": "16G" }
            ]
        }"#;
        let list = parse_plain(list).unwrap();
        assert!(list.problems.is_empty());
        assert_eq!(
            list.repos,
            [
                repo("utsikt", "/home/nannette/projects/utsikt", Bytes::gb(8)),
                repo("mdma", "/srv/mdma", Bytes::gb(16)),
            ]
        );
        assert_eq!(parse_plain("{}").unwrap().repos, []);
    }

    #[test]
    fn a_repo_reads_what_its_entry_gives_it() {
        let list = r#"{ "repos": [{ "dir": "/a", "read": ["~/projects/mdma", "/srv/b"] }] }"#;
        let list = parse_plain(list).unwrap();
        let expected = ["/home/nannette/projects/mdma", "/srv/b"];
        assert_eq!(list.repos[0].read, expected.map(PathBuf::from));
    }

    #[test]
    fn a_bad_entry_is_named_and_the_others_stay() {
        for (entry, why) in [
            (
                r#"{ "dir": "/a", "reads": ["/b"] }"#,
                "entry 2: /a: unknown field `reads`",
            ),
            (
                r#"{ "dir": "/a", "read": ["/b", "/secret"] }"#,
                "entry 2: /secret would give away",
            ),
            (
                r#"{ "dir": "/a", "read": ["b"] }"#,
                "entry 2: \"b\" is neither an absolute path",
            ),
            (r#"{ "dir": "/secret" }"#, "entry 2: /secret would give"),
            (r#"{ "memory": "8G" }"#, "entry 2: missing field `dir`"),
            (r#""/a""#, "entry 2: invalid type: string"),
            (
                r#"{ "dir": "/a", "memory": "lots" }"#,
                "entry 2: /a: an amount of memory is",
            ),
            (
                r#"{ "dir": "a" }"#,
                "entry 2: \"a\" is neither an absolute path nor",
            ),
            (
                r#"{ "dir": "~b/a" }"#,
                "entry 2: \"~b/a\" is neither an absolute path",
            ),
            (
                r#"{ "dir": "/a", "color": "mauve" }"#,
                "entry 2: /a: unknown variant `mauve`, expected one of `red`",
            ),
            (
                r##"{ "dir": "/a", "color": "#ff0000" }"##,
                "entry 2: /a: unknown variant `#ff0000`",
            ),
            (
                r#"{ "dir": "/y/one" }"#,
                "entry 2: /y/one is the repo one, and so is /x/one",
            ),
        ] {
            let list = format!(
                r#"{{ "repos": [{{ "dir": "/x/one" }}, {entry}, {{ "dir": "/x/two" }}] }}"#
            );
            let list = parse_plain(&list).unwrap();
            let names: Vec<_> = list.repos.iter().map(|r| r.name.to_string()).collect();
            assert_eq!(names, ["one", "two"], "{entry}");
            let [problem] = &problems(&list)[..] else {
                panic!("{list:?}");
            };
            assert!(problem.starts_with(why), "{problem}");
        }
    }

    #[test]
    fn a_repo_may_wish_for_a_color() {
        let list = r#"{ "repos": [{ "dir": "/a", "color": "teal" }, { "dir": "/b" }] }"#;
        let list = parse_plain(list).unwrap();
        assert!(list.problems.is_empty(), "{:?}", problems(&list));
        let colors: Vec<_> = list.repos.iter().map(|repo| repo.color).collect();
        assert_eq!(colors, [Some(Color::Teal), None]);
    }

    #[test]
    fn a_repo_may_get_a_key_for_its_hosts() {
        let list = r#"{ "repos": [{ "dir": "/a", "ssh": {
            "key": "be8e0ad8-d545",
            "hosts": ["admin@mdma-stage2.local", "pi@kiosk.local"],
            "known_hosts": "~/.ssh/known_hosts"
        } }] }"#;
        let list = parse_plain(list).unwrap();
        assert!(list.problems.is_empty(), "{:?}", problems(&list));
        let [ssh] = &list.repos[0].ssh[..] else {
            panic!("{:?}", list.repos[0].ssh);
        };
        assert_eq!(ssh.key, "be8e0ad8-d545".parse().unwrap());
        let hosts: Vec<_> = ssh.hosts.iter().map(ToString::to_string).collect();
        assert_eq!(hosts, ["admin@mdma-stage2.local", "pi@kiosk.local"]);
        assert_eq!(
            ssh.known_hosts,
            Path::new("/home/nannette/.ssh/known_hosts")
        );
    }

    #[test]
    fn a_repo_may_get_several_keys_each_for_its_own_hosts() {
        let list = r#"{ "repos": [{ "dir": "/a", "ssh": [
            { "key": "k1", "hosts": ["admin@mdma-stage2.local"], "known_hosts": "/k" },
            { "key": "k2", "hosts": ["admin@prod.local", "pi@kiosk.local"],
              "known_hosts": "~/other" }
        ] }] }"#;
        let list = parse_plain(list).unwrap();
        assert!(list.problems.is_empty(), "{:?}", problems(&list));
        let keys = list.repos[0].ssh.iter().map(|ssh| {
            let hosts: Vec<_> = ssh.hosts.iter().map(ToString::to_string).collect();
            (ssh.key.clone(), hosts, ssh.known_hosts.clone())
        });
        let keys: Vec<_> = keys.collect();
        assert_eq!(
            keys,
            [
                (
                    "k1".parse().unwrap(),
                    vec!["admin@mdma-stage2.local".to_owned()],
                    PathBuf::from("/k")
                ),
                (
                    "k2".parse().unwrap(),
                    vec!["admin@prod.local".into(), "pi@kiosk.local".into()],
                    PathBuf::from("/home/nannette/other")
                ),
            ]
        );
    }

    #[test]
    fn keys_that_share_a_host_or_are_not_there_are_no_keys() {
        let entry = |key: &str, host: &str| {
            format!(r#"{{ "key": "{key}", "hosts": ["{host}"], "known_hosts": "/k" }}"#)
        };
        for (ssh, why) in [
            (
                format!("[{}, {}]", entry("k1", "a@x"), entry("k2", "b@x")),
                "entry 1: ssh: x is listed under two keys",
            ),
            (
                format!("[{}, {}]", entry("k1", "a@x"), entry("k1", "a@y")),
                "entry 1: ssh: key 2 is key 1 again",
            ),
            ("[]".into(), "entry 1: ssh: the list has no key"),
            (
                format!("[{}, {{ \"key\": \"k2\" }}]", entry("k1", "a@x")),
                "entry 1: /a: missing field `hosts`",
            ),
            ("\"k1\"".into(), "entry 1: /a: invalid type: string"),
        ] {
            let list = format!(r#"{{ "repos": [{{ "dir": "/a", "ssh": {ssh} }}] }}"#);
            let list = parse_plain(&list).unwrap();
            assert!(list.repos.is_empty(), "{ssh}");
            let problem = &problems(&list)[0];
            assert!(problem.starts_with(why), "{problem}");
        }
    }

    #[test]
    fn a_key_that_is_not_quite_right_is_no_key() {
        let ssh =
            |fields: &str| format!(r#"{{ "repos": [{{ "dir": "/a", "ssh": {{ {fields} }} }}] }}"#);
        let key = r#""key": "k1""#;
        let hosts = r#""hosts": ["a@x"]"#;
        let known = r#""known_hosts": "/k""#;
        for (fields, why) in [
            (
                format!("{key}, {hosts}, {known}, \"port\": 2"),
                "unknown field `port`",
            ),
            (format!("{hosts}, {known}"), "missing field `key`"),
            (format!("{key}, {hosts}"), "missing field `known_hosts`"),
            (
                format!("{key}, \"hosts\": [], {known}"),
                "ssh: hosts is empty",
            ),
            (
                format!("{key}, \"hosts\": [\"x\"], {known}"),
                "\"x\" is no host",
            ),
            (
                format!("{key}, \"hosts\": [\"a@x\", \"b@x\"], {known}"),
                "ssh: x is listed twice",
            ),
            (
                format!("\"key\": \"a b\", {hosts}, {known}"),
                "a secret's id is",
            ),
            (
                format!("{key}, {hosts}, \"known_hosts\": \"k\""),
                "\"k\" is neither",
            ),
        ] {
            let list = parse_plain(&ssh(&fields)).unwrap();
            assert!(list.repos.is_empty(), "{fields}");
            let problem = &problems(&list)[0];
            assert!(problem.contains(why), "{problem}");
        }
    }

    #[test]
    fn a_repo_may_run_commands_with_a_secret() {
        let list = r#"{ "repos": [{ "dir": "/a", "commands": {
            "ci-runs": { "program": "gh",
                "args": ["run", "list", {"number": "run"}, {"choice": ["a", "b"]}],
                "secret": "be8e0ad8-d545", "env": "GH_TOKEN" }
        } }, { "dir": "/b" }] }"#;
        let list = parse_plain(list).unwrap();
        assert!(list.problems.is_empty(), "{:?}", problems(&list));
        let [(name, runs)] = &list.repos[0].commands.iter().collect::<Vec<_>>()[..] else {
            panic!("{:?}", list.repos[0].commands);
        };
        assert_eq!(name.to_string(), "ci-runs");
        assert_eq!(runs.program(), Path::new("/nix/store/x-gh/bin/gh"));
        assert_eq!(
            runs.args()[2..],
            [
                Arg::Slot {
                    label: "run".into(),
                    kind: SlotKind::Number
                },
                Arg::Slot {
                    label: "a|b".into(),
                    kind: SlotKind::Choice(vec!["a".into(), "b".into()])
                },
            ]
        );
        assert!(!runs.standing());
        assert_eq!(runs.timeout(), std::time::Duration::from_secs(60));
        assert!(list.repos[1].commands.is_empty());
    }

    #[test]
    fn a_command_that_is_refused_takes_its_entry_and_no_other() {
        let command = |fields: &str| {
            format!(
                r#"{{ "repos": [{{ "dir": "/x/one", "commands": {{ "c": {{ {fields} }} }} }},
                    {{ "dir": "/x/two", "read": ["/srv/given"] }}] }}"#
            )
        };
        let ok = r#""program": "gh", "secret": "s", "env": "T""#;
        for (fields, why) in [
            (
                format!("{ok}, \"cwd\": \"/\""),
                "entry 1: /x/one: unknown field `cwd`",
            ),
            (
                r#""program": "gh", "env": "T""#.into(),
                "entry 1: commands: c: give secret and env, or secrets with a project",
            ),
            (
                r#""program": "gh", "secret": "s""#.into(),
                "entry 1: commands: c: give secret and env, or secrets with a project",
            ),
            (
                r#""program": "gh", "secret": "a b", "env": "T""#.into(),
                "entry 1: /x/one: a secret's id is",
            ),
            (
                r#""program": "gh", "secret": "s", "env": "LD_PRELOAD""#.into(),
                "entry 1: /x/one: LD_PRELOAD is not for a secret",
            ),
            (
                r#""program": "gh", "secret": "s", "env": "t""#.into(),
                "entry 1: /x/one: \"t\" is no variable",
            ),
            (
                format!("{ok}, \"args\": [{{\"text\": \"x\"}}]"),
                "entry 1: /x/one: unknown variant `text`",
            ),
            (
                format!("{ok}, \"args\": [1]"),
                "entry 1: /x/one: invalid type: integer",
            ),
            (
                format!("{ok}, \"timeout\": -1"),
                "entry 1: /x/one: invalid value: integer `-1`",
            ),
            (
                format!("{ok}, \"standing\": \"yes\""),
                "entry 1: /x/one: invalid type: string",
            ),
            (
                format!("{ok}, \"timeout\": 0"),
                "entry 1: commands: c: timeout is 1 to 600 seconds",
            ),
            (
                r#""program": "rm", "secret": "s", "env": "T""#.into(),
                "entry 1: commands: c: rm is not on the PATH",
            ),
            (
                r#""program": "two", "secret": "s", "env": "T""#.into(),
                "entry 1: commands: c: two is /x/two/bin/two, in /x/two, where",
            ),
            (
                r#""program": "given", "secret": "s", "env": "T""#.into(),
                "entry 1: commands: c: given is /srv/given/given, in /srv/given,",
            ),
            (
                r#""program": "opt", "secret": "s", "env": "T""#.into(),
                "entry 1: commands: c: opt is /opt/tools/opt, outside /nix/store or /usr, \
                 which is all that a command's box sees",
            ),
        ] {
            let twin = Twin::default()
                .with("gh", "/nix/store/x-gh/bin/gh")
                .with("two", "/x/two/bin/two")
                .with("given", "/srv/given/given")
                .with("opt", "/opt/tools/opt");
            let list = parse_with(&command(&fields), &twin).unwrap();
            let names: Vec<_> = list.repos.iter().map(|r| r.name.to_string()).collect();
            assert_eq!(names, ["two"], "{fields}");
            let [problem] = &problems(&list)[..] else {
                panic!("{list:?}");
            };
            assert!(problem.starts_with(why), "{problem}");
        }
        let list = parse_plain(&command(r#""program": "gh", "secret": "s", "env": "T""#));
        assert_eq!(list.unwrap().repos.len(), 2);
    }

    /// The daemon's PATH, from its devenv shell, has store paths, and no repo's
    /// `.devenv/profile`. One that went through a repo's profile stays refused though it
    /// leads to the store: a session can point its profile at a store path of its own
    /// making, so only a link outside every repo may be followed.
    #[test]
    fn a_program_found_through_a_repos_profile_is_refused() {
        let twin = Twin::default().with_at(
            "gh",
            "/x/one/.devenv/profile/bin/gh",
            "/nix/store/x-gh/bin/gh",
        );
        let list = r#"{ "repos": [
            { "dir": "/x/one", "commands": { "c": { "program": "gh", "secret": "s", "env": "T" } } }
        ] }"#;
        let list = parse_with(list, &twin).unwrap();
        assert!(list.repos.is_empty());
        let why = "entry 1: commands: c: gh is /x/one/.devenv/profile/bin/gh, in /x/one,";
        assert!(problems(&list)[0].starts_with(why), "{:?}", problems(&list));
    }

    #[test]
    fn a_program_in_ludwig_s_data_is_refused() {
        let twin = Twin::default().with_at("gh", "/data/ludwig/homes/one/gh", "/nix/gh");
        let list = r#"{ "repos": [
            { "dir": "/x/one", "commands": { "c": { "program": "gh", "secret": "s", "env": "T" } } }
        ] }"#;
        let list = parse_with(list, &twin).unwrap();
        assert!(list.repos.is_empty());
        let problem = &problems(&list)[0];
        let why = "entry 1: commands: c: gh is /data/ludwig/homes/one/gh, in /data/ludwig,";
        assert!(problem.starts_with(why), "{problem}");
    }

    #[test]
    fn a_program_in_a_bad_entry_s_directory_is_refused_too() {
        let twin = Twin::default().with("gh", "/x/bad/gh");
        let list = r#"{ "repos": [
            { "dir": "/x/bad", "color": "mauve" },
            { "dir": "/x/one", "commands": { "c": { "program": "gh", "secret": "s", "env": "T" } } }
        ] }"#;
        let list = parse_with(list, &twin).unwrap();
        assert!(list.repos.is_empty());
        assert!(problems(&list)[1].starts_with("entry 2: commands: c: gh is /x/bad/gh"));
    }

    #[test]
    fn a_command_name_is_plain_or_the_entry_is_refused() {
        let list = r#"{ "repos": [{ "dir": "/a", "commands": {
            "CI": { "program": "gh", "secret": "s", "env": "T" } } }] }"#;
        let list = parse_plain(list).unwrap();
        assert!(list.repos.is_empty());
        assert!(problems(&list)[0].starts_with("entry 1: /a: \"CI\" is no command name"));
    }

    #[test]
    fn an_unknown_setting_is_named_and_the_entries_stay() {
        let list = parse_plain(r#"{ "repo": [], "repos": [{ "dir": "/a" }] }"#).unwrap();
        assert_eq!(list.repos.len(), 1);
        assert_eq!(problems(&list), ["unknown setting `repo`"]);
    }

    #[test]
    fn the_disks_are_low_under_what_the_list_says() {
        let list = parse_plain(r#"{ "disk": { "warn": "50G" } }"#).unwrap();
        assert_eq!(list.disk.warn, Bytes::gb(50));
        assert!(list.problems.is_empty());
        for text in [r#"{}"#, r#"{ "disk": {} }"#] {
            assert_eq!(parse_plain(text).unwrap().disk.warn, Bytes::gb(20));
        }
        for (text, why) in [
            (r#"{ "disk": { "warn": "lots" } }"#, "an amount of memory"),
            (r#"{ "disk": { "free": "5G" } }"#, "unknown field `free`"),
            (r#"{ "disk": 5 }"#, "invalid type"),
        ] {
            let list = parse_plain(text).unwrap();
            assert_eq!(list.disk.warn, Bytes::gb(20));
            let problems = problems(&list);
            assert!(problems[0].starts_with("disk: "), "{problems:?}");
            assert!(problems[0].contains(why), "{problems:?}");
        }
    }

    #[test]
    fn what_is_no_list_says_where() {
        for (text, why) in [
            ("", "line 1"),
            ("{\n\"repos\": [}", "line 2"),
            (r#"{ "repos": 1 }"#, "line 1"),
            (r#"{ "repos": [], "repos": [] }"#, "duplicate field `repos`"),
        ] {
            let error = parse_plain(text).unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
        }
    }

    #[test]
    fn a_home_that_is_unknown_is_only_missed_when_it_is_needed() {
        let list = r#"{ "repos": [{ "dir": "/a" }, { "dir": "~/b" }] }"#;
        let list = parse(
            list,
            None,
            |_| Ok("a".parse().unwrap()),
            |_| Ok(()),
            &Twin::default(),
            &[],
        )
        .unwrap();
        assert_eq!(list.repos.len(), 1);
        assert!(problems(&list)[0].contains("HOME isn't set"));
    }

    #[test]
    fn the_file_and_its_directories_are_looked_up() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("repos.json");
        let private = Private::new(Some(root.path()), []);
        let none = read(&file, None, &private, OsStr::new(""), Path::new("/data")).unwrap();
        assert!(none.repos.is_empty() && none.problems.is_empty());

        let entries = r#"{ "repos": [{ "dir": "~/gone" }, { "dir": "~/notes" }] }"#;
        std::fs::write(&file, entries).unwrap();
        let dir = root.path().join("notes");
        std::fs::create_dir(&dir).unwrap();
        let list = read(
            &file,
            Some(root.path()),
            &private,
            OsStr::new(""),
            Path::new("/data"),
        )
        .unwrap();
        assert_eq!(list.repos[0].name.to_string(), "notes");
        assert_eq!(list.repos[0].dir, dir);
        assert!(problems(&list)[0].starts_with("entry 1: there is no directory"));

        assert!(matches!(
            read(&dir, None, &private, OsStr::new(""), Path::new("/data")),
            Err(ReposError::Read(_))
        ));
    }

    #[test]
    fn a_session_cannot_rename_its_repo() {
        let root = tempfile::tempdir().unwrap();
        let [utsikt, mdma] = ["utsikt", "mdma"].map(|name| {
            let dir = root.path().join(name);
            for part in ["objects", "refs"] {
                std::fs::create_dir_all(dir.join(".git").join(part)).unwrap();
            }
            std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
            dir
        });
        std::fs::write(utsikt.join(".git/commondir"), "../../mdma/.git\n").unwrap();
        let claimed = repo_of(&utsikt).unwrap().to_string();
        assert_eq!(claimed, "mdma", "git believes what the session wrote");
        assert_eq!(name_at(&utsikt).unwrap().to_string(), "utsikt");
        assert_eq!(name_at(&mdma).unwrap().to_string(), "mdma");
    }

    #[test]
    fn a_link_with_another_name_is_not_a_repo_on_the_list() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("utsikt");
        std::fs::create_dir(&dir).unwrap();
        let link = root.path().join("mdma");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        let error = name_at(&link).unwrap_err().to_string();
        assert!(
            error.ends_with("/utsikt: list that directory itself"),
            "{error}"
        );
    }
}
