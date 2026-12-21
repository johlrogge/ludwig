//! Which repo a directory is in, and the repos that Ludwig starts sessions for. The
//! operator lists those in `repos.toml`.

mod bytes;
mod name;

use std::io;
use std::path::{Path, PathBuf};

use bus::RepoName;
use serde::Deserialize;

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

#[derive(Debug, thiserror::Error)]
pub enum ReposError {
    #[error("cannot read it: {0}")]
    Read(io::Error),
    #[error("line {line}: {why}")]
    Toml { line: usize, why: String },
    #[error("{0:?} is neither an absolute path nor one that starts with ~/")]
    NotAbsolute(String),
    #[error("{0:?} starts with ~, but HOME isn't set to an absolute path")]
    NoHome(String),
    #[error("there is no directory {}", .0.display())]
    NoDirectory(PathBuf),
    #[error(transparent)]
    Name(#[from] NameError),
    #[error("{} and {} are both the repo {name}", .dirs[0].display(), .dirs[1].display())]
    SameName { name: RepoName, dirs: [PathBuf; 2] },
}

/// Unknown keys are errors: a setting that does nothing must not look as if it works.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    #[serde(default)]
    repo: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    dir: String,
    memory: Option<Bytes>,
}

/// The repos in the file, in its order; none if there is no file.
pub fn read(file: &Path, home: Option<&Path>) -> Result<Vec<Repo>, ReposError> {
    match std::fs::read_to_string(file) {
        Ok(text) => parse(&text, home, name_at),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(ReposError::Read(e)),
    }
}

fn name_at(dir: &Path) -> Result<RepoName, ReposError> {
    if !dir.is_dir() {
        return Err(ReposError::NoDirectory(dir.to_owned()));
    }
    Ok(repo_of(dir)?)
}

/// `name_of` tells which repo a directory is in.
fn parse(
    text: &str,
    home: Option<&Path>,
    name_of: impl Fn(&Path) -> Result<RepoName, ReposError>,
) -> Result<Vec<Repo>, ReposError> {
    let list: List = toml::from_str(text).map_err(|e| ReposError::Toml {
        line: line_at(text, e.span().map_or(0, |span| span.start)),
        why: e.message().to_owned(),
    })?;
    let mut repos: Vec<Repo> = Vec::new();
    for Entry { dir, memory } in list.repo {
        let dir = absolute(dir, home)?;
        let name = name_of(&dir)?;
        if let Some(other) = repos.iter().find(|repo| repo.name == name) {
            let dirs = [other.dir.clone(), dir];
            return Err(ReposError::SameName { name, dirs });
        }
        let memory = memory.unwrap_or(DEFAULT_MEMORY);
        repos.push(Repo { name, dir, memory });
    }
    Ok(repos)
}

fn absolute(dir: String, home: Option<&Path>) -> Result<PathBuf, ReposError> {
    let in_home = match dir.strip_prefix('~') {
        Some("") => Some(""),
        Some(rest) => rest.strip_prefix('/'),
        None => None,
    };
    match (in_home, home) {
        (Some(rest), Some(home)) => Ok(home.join(rest.trim_start_matches('/'))),
        (Some(_), None) => Err(ReposError::NoHome(dir)),
        (None, _) if Path::new(&dir).is_absolute() => Ok(dir.into()),
        (None, _) => Err(ReposError::NotAbsolute(dir)),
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
    fn parse_plain(text: &str) -> Result<Vec<Repo>, ReposError> {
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

    #[test]
    fn repos_keep_their_order_and_get_the_default_limit() {
        let list = r#"
            [[repo]]
            dir = "~/projects/utsikt"

            [[repo]]
            dir = "/srv/mdma"
            memory = "16G"
        "#;
        assert_eq!(
            parse_plain(list).unwrap(),
            [
                repo("utsikt", "/home/nannette/projects/utsikt", Bytes::gb(8)),
                repo("mdma", "/srv/mdma", Bytes::gb(16)),
            ]
        );
        assert_eq!(parse_plain("").unwrap(), []);
    }

    #[test]
    fn a_broken_list_says_what_is_wrong() {
        for (list, why) in [
            (
                "[[repo]]\ndir = \"/a\"\nread = [\"/b\"]",
                "line 3: unknown field `read`",
            ),
            ("\n[[repos]]\ndir = \"/a\"", "line 2: unknown field `repos`"),
            ("[[repo]]\nmemory = \"8G\"", "line 1: missing field `dir`"),
            (
                "[[repo]]\ndir = \"/a\"\nmemory = \"lots\"",
                "line 3: an amount of memory is",
            ),
            ("[[repo]\n", "line 1: "),
            (
                "[[repo]]\ndir = \"a\"",
                "\"a\" is neither an absolute path nor",
            ),
            (
                "[[repo]]\ndir = \"~b/a\"",
                "\"~b/a\" is neither an absolute path",
            ),
            (
                "[[repo]]\ndir = \"/x/a\"\n[[repo]]\ndir = \"/y/a\"",
                "/x/a and /y/a are both the repo a",
            ),
        ] {
            let error = parse_plain(list).unwrap_err().to_string();
            assert!(error.starts_with(why), "{list}: {error}");
        }
    }

    #[test]
    fn a_home_that_is_unknown_is_only_missed_when_it_is_needed() {
        let name_of = |_: &Path| Ok("a".parse().unwrap());
        assert!(parse("[[repo]]\ndir = \"/a\"", None, name_of).is_ok());
        let error = parse("[[repo]]\ndir = \"~/a\"", None, name_of);
        assert!(matches!(error, Err(ReposError::NoHome(_))));
    }

    #[test]
    fn the_file_and_its_directories_are_looked_up() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("repos.toml");
        assert_eq!(read(&file, None).unwrap(), []);

        std::fs::write(&file, "[[repo]]\ndir = \"~/notes\"").unwrap();
        let missing = read(&file, Some(root.path()));
        assert!(matches!(missing, Err(ReposError::NoDirectory(_))));

        let dir = root.path().join("notes");
        std::fs::create_dir(&dir).unwrap();
        let repos = read(&file, Some(root.path())).unwrap();
        assert_eq!(repos[0].name.to_string(), "notes");
        assert_eq!(repos[0].dir, dir);

        assert!(matches!(read(&dir, None), Err(ReposError::Read(_))));
    }
}
