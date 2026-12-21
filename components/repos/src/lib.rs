//! Which repo a directory is in, and the repos that Ludwig starts sessions for. The
//! operator lists those in `repos.json`.

mod bytes;
mod name;

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use bus::RepoName;
use serde::Deserialize;
use serde_json::Value;

pub use bytes::{BadBytes, Bytes};
pub use name::{NameError, repo_of};

/// What a session may use when the list doesn't say.
const DEFAULT_MEMORY: Bytes = Bytes::gb(8);

/// A repo that Ludwig can start a session for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub name: RepoName,
    pub dir: PathBuf,
    /// The most memory that its session may use.
    pub memory: Bytes,
}

/// The operator's list, without the entries that are of no use.
#[derive(Debug, Default)]
pub struct List {
    /// In the order of the file.
    pub repos: Vec<Repo>,
    /// What is wrong with the rest.
    pub problems: Vec<BadEntry>,
}

#[derive(Debug, thiserror::Error)]
pub enum BadEntry {
    /// `number` counts the entries from 1.
    #[error("entry {number}: {why}")]
    Repo { number: usize, why: EntryError },
    /// Anything beside the entries, such as `repo` for `repos`.
    #[error("unknown setting `{0}`")]
    Setting(String),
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
    Name(#[from] NameError),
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
    #[serde(flatten)]
    unknown: BTreeMap<String, Value>,
}

/// Unknown keys are errors: a setting that does nothing must not look as if it works.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    dir: String,
    memory: Option<Bytes>,
}

/// The operator's list; an empty one if there is no file.
pub fn read(file: &Path, home: Option<&Path>) -> Result<List, ReposError> {
    match std::fs::read_to_string(file) {
        Ok(text) => parse(&text, home, name_at),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(List::default()),
        Err(e) => Err(ReposError::Read(e)),
    }
}

fn name_at(dir: &Path) -> Result<RepoName, EntryError> {
    if !dir.is_dir() {
        return Err(EntryError::NoDirectory(dir.to_owned()));
    }
    Ok(repo_of(dir)?)
}

/// `name_of` tells which repo a directory is in.
fn parse(
    text: &str,
    home: Option<&Path>,
    name_of: impl Fn(&Path) -> Result<RepoName, EntryError>,
) -> Result<List, ReposError> {
    let File { repos, unknown } = serde_json::from_str(text)?;
    let mut list = List {
        repos: Vec::new(),
        problems: unknown.into_keys().map(BadEntry::Setting).collect(),
    };
    for (entry, number) in repos.into_iter().zip(1..) {
        match repo(entry, home, &name_of, &list.repos) {
            Ok(repo) => list.repos.push(repo),
            Err(why) => list.problems.push(BadEntry::Repo { number, why }),
        }
    }
    Ok(list)
}

fn repo(
    entry: Value,
    home: Option<&Path>,
    name_of: impl Fn(&Path) -> Result<RepoName, EntryError>,
    others: &[Repo],
) -> Result<Repo, EntryError> {
    let named = entry.get("dir").and_then(Value::as_str);
    let named = named.map(|dir| format!("{dir}: ")).unwrap_or_default();
    let entry = Entry::deserialize(entry);
    let Entry { dir, memory } = entry.map_err(|e| EntryError::Json(format!("{named}{e}")))?;
    let dir = absolute(dir, home)?;
    let name = name_of(&dir)?;
    if let Some(first) = others.iter().find(|repo| repo.name == name) {
        let first = first.dir.clone();
        return Err(EntryError::SameName { name, dir, first });
    }
    let memory = memory.unwrap_or(DEFAULT_MEMORY);
    Ok(Repo { name, dir, memory })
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

    /// Every directory is the repo that its last part names.
    fn parse_plain(text: &str) -> Result<List, ReposError> {
        parse(text, Some(Path::new("/home/nannette")), |dir| {
            let name = dir.file_name().unwrap().to_str().unwrap();
            Ok(name.parse().unwrap())
        })
    }

    fn repo(name: &str, dir: &str, memory: Bytes) -> Repo {
        Repo {
            name: name.parse().unwrap(),
            dir: dir.into(),
            memory,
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
    fn a_bad_entry_is_named_and_the_others_stay() {
        for (entry, why) in [
            (
                r#"{ "dir": "/a", "read": ["/b"] }"#,
                "entry 2: /a: unknown field `read`",
            ),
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
    fn an_unknown_setting_is_named_and_the_entries_stay() {
        let list = parse_plain(r#"{ "repo": [], "repos": [{ "dir": "/a" }] }"#).unwrap();
        assert_eq!(list.repos.len(), 1);
        assert_eq!(problems(&list), ["unknown setting `repo`"]);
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
        let list = parse(list, None, |_| Ok("a".parse().unwrap())).unwrap();
        assert_eq!(list.repos.len(), 1);
        assert!(problems(&list)[0].contains("HOME isn't set"));
    }

    #[test]
    fn the_file_and_its_directories_are_looked_up() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("repos.json");
        let none = read(&file, None).unwrap();
        assert!(none.repos.is_empty() && none.problems.is_empty());

        let entries = r#"{ "repos": [{ "dir": "~/gone" }, { "dir": "~/notes" }] }"#;
        std::fs::write(&file, entries).unwrap();
        let dir = root.path().join("notes");
        std::fs::create_dir(&dir).unwrap();
        let list = read(&file, Some(root.path())).unwrap();
        assert_eq!(list.repos[0].name.to_string(), "notes");
        assert_eq!(list.repos[0].dir, dir);
        assert!(problems(&list)[0].starts_with("entry 1: there is no directory"));

        assert!(matches!(read(&dir, None), Err(ReposError::Read(_))));
    }
}
