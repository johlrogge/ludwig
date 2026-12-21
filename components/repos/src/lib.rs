//! Which repo a directory is in, and the repos that Ludwig starts sessions for. The
//! operator lists those in `repos.toml`.

mod bytes;
mod name;

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use bus::RepoName;
use serde::Deserialize;
use toml::Spanned;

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
#[error("line {line}: {why}")]
pub struct BadEntry {
    line: usize,
    why: EntryError,
}

#[derive(Debug, thiserror::Error)]
pub enum EntryError {
    #[error("{0}")]
    Toml(String),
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
    Toml(BadEntry),
}

/// Each entry is read by itself, so that a bad one doesn't take the others with it.
#[derive(Deserialize)]
struct File {
    #[serde(default)]
    repo: Vec<Spanned<toml::Value>>,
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
    let bad_file = |e: toml::de::Error| {
        ReposError::Toml(BadEntry {
            line: line_at(text, e.span().map_or(0, |span| span.start)),
            why: EntryError::Toml(e.message().to_owned()),
        })
    };
    let file: File = toml::from_str(text).map_err(bad_file)?;
    let mut list = List {
        repos: Vec::new(),
        problems: unknown_settings(text).map_err(bad_file)?,
    };
    for entry in file.repo {
        let line = line_at(text, entry.span().start);
        match repo(entry.into_inner(), home, &name_of, &list.repos) {
            Ok(repo) => list.repos.push(repo),
            Err(why) => list.problems.push(BadEntry { line, why }),
        }
    }
    Ok(list)
}

/// Everything outside the entries, such as `[[repos]]` for `[[repo]]`.
fn unknown_settings(text: &str) -> Result<Vec<BadEntry>, toml::de::Error> {
    let settings: BTreeMap<Spanned<String>, toml::Value> = toml::from_str(text)?;
    let unknown = settings.keys().filter(|key| key.get_ref() != "repo");
    let bad = unknown.map(|key| BadEntry {
        line: line_at(text, key.span().start),
        why: EntryError::Toml(format!("unknown setting `{}`", key.get_ref())),
    });
    Ok(bad.collect())
}

fn repo(
    entry: toml::Value,
    home: Option<&Path>,
    name_of: impl Fn(&Path) -> Result<RepoName, EntryError>,
    others: &[Repo],
) -> Result<Repo, EntryError> {
    let named = entry.get("dir").and_then(toml::Value::as_str);
    let named = named.map(|dir| format!("{dir}: ")).unwrap_or_default();
    let entry = Entry::deserialize(entry);
    let Entry { dir, memory } =
        entry.map_err(|e| EntryError::Toml(format!("{named}{}", e.message())))?;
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

fn line_at(text: &str, offset: usize) -> usize {
    let before = &text.as_bytes()[..offset.min(text.len())];
    before.iter().filter(|b| **b == b'\n').count() + 1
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
        let list = r#"
            [[repo]]
            dir = "~/projects/utsikt"

            [[repo]]
            dir = "/srv/mdma"
            memory = "16G"
        "#;
        let list = parse_plain(list).unwrap();
        assert!(list.problems.is_empty());
        assert_eq!(
            list.repos,
            [
                repo("utsikt", "/home/nannette/projects/utsikt", Bytes::gb(8)),
                repo("mdma", "/srv/mdma", Bytes::gb(16)),
            ]
        );
        assert_eq!(parse_plain("").unwrap().repos, []);
    }

    #[test]
    fn a_bad_entry_is_named_and_the_others_stay() {
        let good = |dir: &str| format!("[[repo]]\ndir = \"/x/{dir}\"\n");
        for (entry, why) in [
            (
                "[[repo]]\ndir = \"/a\"\nread = [\"/b\"]\n",
                "line 3: /a: unknown field `read`",
            ),
            ("[[repo]]\nmemory = \"8G\"\n", "line 3: missing field `dir`"),
            (
                "[[repo]]\ndir = \"/a\"\nmemory = \"lots\"\n",
                "line 3: /a: an amount of memory is",
            ),
            (
                "[[repo]]\ndir = \"a\"\n",
                "line 3: \"a\" is neither an absolute path nor",
            ),
            (
                "[[repo]]\ndir = \"~b/a\"\n",
                "line 3: \"~b/a\" is neither an absolute path",
            ),
            (
                "[[repo]]\ndir = \"/y/one\"\n",
                "line 3: /y/one is the repo one, and so is /x/one",
            ),
            (
                "[[repos]]\ndir = \"/a\"\n",
                "line 3: unknown setting `repos`",
            ),
        ] {
            let list = parse_plain(&[&good("one"), entry, &good("two")].concat()).unwrap();
            let names: Vec<_> = list.repos.iter().map(|r| r.name.to_string()).collect();
            assert_eq!(names, ["one", "two"], "{entry}");
            let [problem] = &problems(&list)[..] else {
                panic!("{list:?}");
            };
            assert!(problem.starts_with(why), "{problem}");
        }
    }

    #[test]
    fn what_is_no_toml_is_no_list() {
        for (text, line) in [("\n[[repo]\n", "line 2: "), ("[repo]\ndir = 1", "line 1: ")] {
            let error = parse_plain(text).unwrap_err().to_string();
            assert!(error.starts_with(line), "{error}");
        }
    }

    #[test]
    fn a_home_that_is_unknown_is_only_missed_when_it_is_needed() {
        let list = "[[repo]]\ndir = \"/a\"\n[[repo]]\ndir = \"~/b\"";
        let list = parse(list, None, |_| Ok("a".parse().unwrap())).unwrap();
        assert_eq!(list.repos.len(), 1);
        assert!(problems(&list)[0].contains("HOME isn't set"));
    }

    #[test]
    fn the_file_and_its_directories_are_looked_up() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("repos.toml");
        let none = read(&file, None).unwrap();
        assert!(none.repos.is_empty() && none.problems.is_empty());

        let entries = "[[repo]]\ndir = \"~/gone\"\n[[repo]]\ndir = \"~/notes\"";
        std::fs::write(&file, entries).unwrap();
        let dir = root.path().join("notes");
        std::fs::create_dir(&dir).unwrap();
        let list = read(&file, Some(root.path())).unwrap();
        assert_eq!(list.repos[0].name.to_string(), "notes");
        assert_eq!(list.repos[0].dir, dir);
        assert!(problems(&list)[0].starts_with("line 1: there is no directory"));

        assert!(matches!(read(&dir, None), Err(ReposError::Read(_))));
    }
}
