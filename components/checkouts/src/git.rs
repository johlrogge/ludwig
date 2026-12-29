//! The files of a repo's branch, read from its own `.git`. A session writes there, so
//! nothing in it is trusted:
//!
//! - git reads it in a box of its own (see [`Boxer`]): the `.git` read-only, no network,
//!   no home, an empty environment, so that a git that obeys settings that a session wrote
//!   still reaches nothing;
//! - git runs without the operator's and the system's settings, with those of the repo's
//!   that run programs, fetch or replace objects overridden, and a repo whose settings
//!   could make git fetch, or read other files, is refused;
//! - every file must hash to its id, and be text, and the tree's id is worked out here;
//! - the files are kept in Ludwig's own store, by their tree, and what runs and what the
//!   operator reads come from there, never from `.git` again.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use program::{CallError, Program, call_with};

use crate::{
    Branch, CheckoutError, Checkouts, Diff, Export, MOST_FILES, RepoPath, TreeId, plain_path,
};

/// How long git may take for one step.
const LIMIT: Duration = Duration::from_secs(30);

/// What in a repo's `.git` would have git read another repo's files.
const ELSEWHERE: [&str; 3] = [
    "commondir",
    "objects/info/alternates",
    "objects/info/http-alternates",
];

/// Settings of the repo's that are overridden: none of them runs anything, fetches,
/// cleans up or takes the place of an object.
const OVERRIDES: [&str; 10] = [
    "core.fsmonitor=false",
    "core.hooksPath=/dev/null",
    "core.attributesFile=/dev/null",
    "core.bare=true",
    "core.quotePath=false",
    "gc.auto=0",
    "maintenance.auto=false",
    "diff.external=",
    "protocol.allow=never",
    "fetch.recurseSubmodules=false",
];

/// The environment of every git that Ludwig runs, and nothing else.
const ENV: [(&str, &str); 9] = [
    ("LANG", "C"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_ATTR_NOSYSTEM", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_PROTOCOL_FROM_USER", "0"),
];

/// git in a box: the command line up to git's own arguments, for a repo's `.git`. That is
/// the daemon's own descriptor of it, `/proc/<pid>/fd/<n>`, which leads to the directory
/// that was opened and checked, never to whatever has its name by then.
pub type Boxer = Box<dyn Fn(&Path) -> Result<Boxed, String> + Send + Sync>;

/// A repo's `.git`, open while git reads it.
struct Opened {
    dir: PathBuf,
    /// Its device and inode, as `stat -c %d:%i` prints them.
    identity: String,
    _fd: std::os::fd::OwnedFd,
}

/// A command line that runs a program in git's box (empty: no box), where the repo's
/// `.git` is in it, and where git, a shell and `stat` are.
pub struct Boxed {
    pub line: Vec<OsString>,
    pub git_dir: PathBuf,
    pub git: PathBuf,
    pub sh: PathBuf,
    pub stat: PathBuf,
}

/// Runs git only if the `.git` in its box is the directory that Ludwig opened and checked:
/// a box's mounts don't change, so a link put in place of `.git` meanwhile gets nothing
/// read.
const GUARD: &str = r#"[ "$("$1" -L -c %d:%i -- "$2")" = "$3" ] || {
    echo "$2 is not the .git that Ludwig checked" >&2; exit 125; }
shift 3; exec "$@""#;

/// git in its box, for any repo: what Ludwig reads of a `.git` goes through this, never
/// through a git of its own.
pub struct GitBox {
    boxer: Boxer,
}

/// A repo's `.git`, opened, checked and its settings settled: git asks it what it holds,
/// in its box, and nothing else.
pub struct OpenGit<'a> {
    with: &'a GitBox,
    opened: Opened,
    /// The settings of its own `.git/config`, as `git config --list` gives them: each
    /// key, its section and name in lowercase, and its value.
    settings: Vec<(String, String)>,
}

impl GitBox {
    pub fn new(boxer: Boxer) -> Self {
        Self { boxer }
    }

    /// git as it is, outside any box: for tests of repos that they made themselves.
    #[cfg(any(test, feature = "test-support"))]
    pub fn unboxed() -> Self {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let found = |name| Program::find(name, &path).path().unwrap().to_owned();
        let (sh, stat, git) = (found("sh"), found("stat"), found("git"));
        Self::new(Box::new(move |git_dir| {
            Ok(Boxed {
                line: vec![],
                git_dir: git_dir.to_owned(),
                git: git.clone(),
                sh: sh.clone(),
                stat: stat.clone(),
            })
        }))
    }

    /// The repo's `.git`, opened once and never through a link, and refused if its own
    /// settings could have git fetch, or read what isn't in it: what is checked here is
    /// what every git of it reads, whatever has the name by then.
    pub fn read(&self, repo: &Path) -> Result<OpenGit<'_>, CheckoutError> {
        let opened = self.open(repo)?;
        let mut git = OpenGit {
            with: self,
            opened,
            settings: Vec::new(),
        };
        git.settings = git.settle()?;
        Ok(git)
    }

    fn open(&self, repo: &Path) -> Result<Opened, CheckoutError> {
        use rustix::fs::{AtFlags, Mode, OFlags};
        let no_repo = |why: String| CheckoutError::NoRepo {
            repo: repo.to_owned(),
            why,
        };
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd =
            rustix::fs::open(repo.join(".git"), flags, Mode::empty()).map_err(|e| match e {
                rustix::io::Errno::NOTDIR | rustix::io::Errno::LOOP => {
                    no_repo(".git is no directory".into())
                }
                e => no_repo(io::Error::from(e).to_string()),
            })?;
        for file in ELSEWHERE {
            if rustix::fs::statat(&fd, file, AtFlags::SYMLINK_NOFOLLOW).is_ok() {
                return Err(no_repo(format!(
                    ".git/{file} would have git read another repo's files"
                )));
            }
        }
        let found = rustix::fs::fstat(&fd).map_err(|e| no_repo(io::Error::from(e).to_string()))?;
        Ok(Opened {
            dir: repo.join(".git"),
            identity: format!("{}:{}", found.st_dev, found.st_ino),
            _fd: fd,
        })
    }
}

impl OpenGit<'_> {
    /// git, in its box, on the opened `.git`, with nothing of the operator's and the
    /// overrides, but without a `--git-dir`. Also where the `.git` is in the box.
    fn boxed(&self) -> Result<(Command, PathBuf), CheckoutError> {
        let boxed = (self.with.boxer)(&self.opened.dir).map_err(CheckoutError::Git)?;
        let mut line = boxed.line;
        line.extend([boxed.sh.into(), "-c".into(), GUARD.into(), "sh".into()]);
        line.extend([boxed.stat.into(), boxed.git_dir.clone().into()]);
        line.extend([self.opened.identity.clone().into(), boxed.git.into()]);
        let [first, rest @ ..] = &line[..] else {
            unreachable!("the line has the guard");
        };
        let mut command = Command::new(first);
        command.args(rest).env_clear();
        command.envs(ENV);
        for setting in OVERRIDES {
            command.args(["-c", setting]);
        }
        Ok((command, boxed.git_dir))
    }

    /// git, in its box, on the opened `.git`.
    fn git(&self) -> Result<Command, CheckoutError> {
        let (mut command, git_dir) = self.boxed()?;
        let mut flag = OsString::from("--git-dir=");
        flag.push(&git_dir);
        command.arg(flag);
        command.args(["--literal-pathspecs", "--no-replace-objects"]);
        Ok(command)
    }

    /// What git prints for `args`, given `input`; an error if it fails.
    pub fn ask(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>, CheckoutError> {
        let mut git = self.git()?;
        git.args(args);
        let failed = |e: CallError| CheckoutError::Git(e.to_string());
        let output = call_with(&mut git, input, LIMIT).map_err(failed)?;
        Ok(output.to_vec())
    }

    /// The settings of the repo's own `.git/config`, each key's section and name in
    /// lowercase.
    pub fn settings(&self) -> &[(String, String)] {
        &self.settings
    }

    /// Which of these files, as named in `.git`, are there, links too, without following
    /// one.
    pub fn present<'a>(&self, files: &[&'a str]) -> Vec<&'a str> {
        use rustix::fs::AtFlags;
        let there = |file: &&str| {
            rustix::fs::statat(&self.opened._fd, *file, AtFlags::SYMLINK_NOFOLLOW).is_ok()
        };
        files.iter().copied().filter(there).collect()
    }

    /// The names in a directory of `.git`, such as `hooks`, never through a link; `None` if
    /// it isn't there.
    pub fn listed(&self, dir: &RepoPath) -> Result<Option<Vec<String>>, CheckoutError> {
        use rustix::fs::{Mode, OFlags};
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let unread = |e: rustix::io::Errno| {
            CheckoutError::Refused(format!(".git/{dir}: {}", io::Error::from(e)))
        };
        let fd = match rustix::fs::openat(&self.opened._fd, dir.as_str(), flags, Mode::empty()) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(unread(e)),
        };
        let mut names = Vec::new();
        for entry in rustix::fs::Dir::read_from(&fd).map_err(unread)? {
            let entry = entry.map_err(unread)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name != "." && name != ".." {
                names.push(name);
            }
        }
        names.sort();
        Ok(Some(names))
    }

    /// Refused if the repo's own settings could have git fetch, or read what isn't in it;
    /// else they all.
    fn settle(&self) -> Result<Vec<(String, String)>, CheckoutError> {
        let (mut git, git_dir) = self.boxed()?;
        let file = git_dir.join("config");
        git.arg("config").arg("--file").arg(file);
        git.args(["--no-includes", "--list", "-z"]);
        let failed = |e: CallError| CheckoutError::Git(e.to_string());
        let listed = call_with(&mut git, &[], LIMIT).map_err(failed)?;
        settings(&listed)?;
        Ok(pairs(&listed))
    }
}

pub struct GitCheckouts {
    /// For diffs of Ludwig's own copies, which no repo has a say in.
    git: Program,
    boxes: GitBox,
    /// Where the files of each tree are kept, by its id, for the operator alone.
    store: PathBuf,
}

impl GitCheckouts {
    pub fn new(git: Program, boxes: GitBox, store: PathBuf) -> Self {
        Self { git, boxes, store }
    }

    /// git as it is, outside any box: for tests of repos that they made themselves.
    #[cfg(test)]
    fn unboxed(store: PathBuf) -> Self {
        let path = std::env::var_os("PATH").unwrap_or_default();
        Self::new(Program::find("git", &path), GitBox::unboxed(), store)
    }

    fn open(&self, repo: &Path) -> Result<OpenGit<'_>, CheckoutError> {
        self.boxes.read(repo)
    }

    fn ask(&self, opened: &OpenGit, args: &[&str], input: &[u8]) -> Result<Vec<u8>, CheckoutError> {
        opened.ask(args, input)
    }

    /// The files of `paths` at the tip of `branch`, each a text file whose bytes hash to
    /// its id.
    fn files(
        &self,
        repo: &Path,
        branch: &Branch,
        paths: &[RepoPath],
    ) -> Result<Vec<(Entry, Vec<u8>)>, CheckoutError> {
        let repo = &self.open(repo)?;
        let tip = format!("refs/heads/{branch}^{{commit}}");
        let verify = ["rev-parse", "--verify", "--quiet", "--end-of-options", &tip];
        let commit = match self.ask(repo, &verify, &[]) {
            Err(CheckoutError::Git(_)) => Err(CheckoutError::NoBranch(branch.clone())),
            asked => asked,
        }?;
        let commit = String::from_utf8_lossy(&commit).trim().to_owned();
        let mut args = vec!["ls-tree", "-r", "-z", "--full-tree", &commit, "--"];
        args.extend(paths.iter().map(RepoPath::as_str));
        let entries = entries(&self.ask(repo, &args, &[])?)?;
        for path in paths {
            let under = |entry: &Entry| match entry.path.parse::<RepoPath>() {
                Ok(at) => path.holds(&at),
                Err(_) => false,
            };
            if !entries.iter().any(under) {
                let (path, branch) = (path.clone(), branch.clone());
                return Err(CheckoutError::NoPath { path, branch });
            }
        }
        if entries.len() > MOST_FILES {
            return Err(CheckoutError::Refused(format!(
                "the listed paths have {} files, more than the {MOST_FILES} an errand may have",
                entries.len()
            )));
        }
        entries.iter().try_for_each(Entry::as_file)?;
        let mut input = Vec::new();
        for entry in &entries {
            input.extend_from_slice(format!("{}\n", entry.oid).as_bytes());
        }
        let batch = self.ask(repo, &["cat-file", "--batch"], &input)?;
        let contents = batch_contents(&batch, entries.len())?;
        let mut files = Vec::new();
        for (entry, (oid, bytes)) in entries.into_iter().zip(contents) {
            if oid != entry.oid || object_id("blob", &bytes, oid.len()) != oid {
                return Err(CheckoutError::Refused(format!(
                    "{}: what .git holds for it is not what git made: it was changed",
                    entry.path
                )));
            }
            if std::str::from_utf8(&bytes).is_err() || bytes.contains(&0) {
                return Err(CheckoutError::Refused(format!(
                    "{}: not text, so the operator couldn't read what runs",
                    entry.path
                )));
            }
            files.push((entry, bytes));
        }
        Ok(files)
    }

    /// Where the files of `tree` are kept, if they are.
    fn kept(&self, tree: &TreeId) -> Result<PathBuf, CheckoutError> {
        let dir = self.store.join(tree.as_str());
        match dir.is_dir() {
            true => Ok(dir),
            false => Err(CheckoutError::Gone(tree.clone())),
        }
    }

    /// Keep the files as `tree`, unless they are kept already: written beside, then put in
    /// place whole.
    fn keep(&self, tree: &TreeId, files: &[(Entry, Vec<u8>)]) -> Result<(), CheckoutError> {
        let written = |e: io::Error| CheckoutError::Write(e.to_string());
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.store)
            .map_err(written)?;
        fs::set_permissions(&self.store, Permissions::from_mode(0o700)).map_err(written)?;
        let place = self.store.join(tree.as_str());
        if place.is_dir() {
            return Ok(());
        }
        let new = tempfile::Builder::new()
            .prefix(".new-")
            .tempdir_in(&self.store)
            .map_err(written)?;
        write_all(new.path(), files)?;
        match fs::rename(new.path(), &place) {
            Ok(()) => Ok(()),
            // Another kept it first.
            Err(_) if place.is_dir() => Ok(()),
            Err(e) => Err(written(e)),
        }
    }
}

impl Checkouts for GitCheckouts {
    fn tree(
        &self,
        repo: &Path,
        branch: &Branch,
        paths: &[RepoPath],
    ) -> Result<TreeId, CheckoutError> {
        let files = self.files(repo, branch, paths)?;
        let length = files.first().map_or(40, |(entry, _)| entry.oid.len());
        let tree = tree_id(&files, length)?;
        self.keep(&tree, &files)?;
        Ok(tree)
    }

    fn export(&self, _: &Path, tree: &TreeId) -> Result<Export, CheckoutError> {
        let kept = self.kept(tree)?;
        let dir = private_dir()?;
        copy(&kept, dir.path()).map_err(|e| CheckoutError::Write(e.to_string()))?;
        Ok(Export {
            path: dir.path().to_owned(),
            _dir: Some(dir),
        })
    }

    /// Of Ludwig's own copies, outside every repo: never what `.git` says when git reads it
    /// again.
    fn diff(&self, _: &Path, from: Option<&TreeId>, to: &TreeId) -> Result<Diff, CheckoutError> {
        let old = from.map(|from| self.kept(from)).transpose()?;
        let new = self.kept(to)?;
        let dir = private_dir()?;
        let written = |e: io::Error| CheckoutError::Write(e.to_string());
        let [a, b] = ["a", "b"].map(|side| dir.path().join(side));
        fs::create_dir(&a).map_err(written)?;
        if let Some(old) = &old {
            copy(old, &a).map_err(written)?;
        }
        fs::create_dir(&b).map_err(written)?;
        copy(&new, &b).map_err(written)?;
        let git = self
            .git
            .path()
            .map_err(|e| CheckoutError::Git(e.to_string()))?;
        let mut command = Command::new(git);
        command.env_clear().envs(ENV).current_dir(dir.path());
        // In no repo, so that no repo's settings count.
        command.env("GIT_CEILING_DIRECTORIES", dir.path());
        command.args(["-c", "core.attributesFile=/dev/null", "diff", "--no-index"]);
        command.args(["--text", "--no-color", "--no-ext-diff", "--no-textconv"]);
        command.args(["--no-renames", "--no-prefix", "--", "a", "b"]);
        let ran = program::run(&mut command, LIMIT);
        let ran = ran.map_err(|e| CheckoutError::Git(e.to_string()))?;
        let text = String::from_utf8_lossy(&ran.output);
        // 1 says that they differ.
        if !matches!(ran.status.code(), Some(0 | 1)) {
            let why = format!("{}: {}", ran.status, text.trim());
            return Err(CheckoutError::Git(why));
        }
        let mut diff = Diff::cut(&text);
        diff.truncated |= ran.truncated;
        Ok(diff)
    }
}

/// Why the repo's settings, as `git config --list -z` lists them, could have git fetch,
/// or read what isn't in the repo.
fn settings(listed: &[u8]) -> Result<(), CheckoutError> {
    let refused = |why: String| Err(CheckoutError::Refused(format!(".git/config: {why}")));
    for setting in listed.split(|&b| b == 0).filter(|s| !s.is_empty()) {
        let setting = String::from_utf8_lossy(setting);
        let (key, value) = setting.split_once('\n').unwrap_or((&setting, ""));
        let key = key.to_ascii_lowercase();
        let remote = key.strip_prefix("remote.");
        let fine = match &*key {
            "core.repositoryformatversion" => matches!(value, "0" | "1"),
            "extensions.objectformat" => matches!(value, "sha1" | "sha256"),
            _ if key.starts_with("extensions.") => false,
            _ if key.starts_with("include.") || key.starts_with("includeif.") => false,
            _ => !remote.is_some_and(|rest| {
                rest.ends_with(".promisor") || rest.ends_with(".partialclonefilter")
            }),
        };
        if !fine {
            return refused(format!(
                "{key} could have git fetch, or read what isn't in the repo"
            ));
        }
    }
    Ok(())
}

/// The settings, as `git config --list -z` lists them: each key, its section and name in
/// lowercase, and its value.
fn pairs(listed: &[u8]) -> Vec<(String, String)> {
    let listed = listed.split(|&b| b == 0).filter(|s| !s.is_empty());
    // As git compares a key: its section and its name in lowercase, and what is between
    // them, such as a remote's name, as it is.
    let lowercase = |key: &str| {
        let (section, rest) = key.split_once('.').unwrap_or((key, ""));
        let section = section.to_ascii_lowercase();
        match rest.rsplit_once('.') {
            Some((between, name)) => {
                format!("{section}.{between}.{}", name.to_ascii_lowercase())
            }
            None => format!("{section}.{}", rest.to_ascii_lowercase()),
        }
    };
    let pair = |setting: &[u8]| {
        let setting = String::from_utf8_lossy(setting);
        let (key, value) = setting.split_once('\n').unwrap_or((&setting, ""));
        (lowercase(key), value.to_owned())
    };
    listed.map(pair).collect()
}

/// What `git cat-file --batch` gave for `count` objects: each one's id and bytes.
fn batch_contents(batch: &[u8], count: usize) -> Result<Vec<(String, Vec<u8>)>, CheckoutError> {
    let bad = || CheckoutError::Git("git cat-file gave something else than the files".into());
    let mut at = 0;
    let mut objects = Vec::new();
    for _ in 0..count {
        let end = batch[at..]
            .iter()
            .position(|&b| b == b'\n')
            .ok_or_else(bad)?
            + at;
        let header = std::str::from_utf8(&batch[at..end]).map_err(|_| bad())?;
        let mut parts = header.split(' ');
        let (oid, kind, size) = (parts.next(), parts.next(), parts.next());
        let (Some(oid), Some("blob"), Some(size)) = (oid, kind, size) else {
            return Err(CheckoutError::Refused(format!(
                "{header}: not a file that .git has"
            )));
        };
        let size: usize = size.parse().map_err(|_| bad())?;
        let start = end + 1;
        let bytes = batch.get(start..start + size).ok_or_else(bad)?;
        objects.push((oid.to_owned(), bytes.to_vec()));
        at = start + size + 1;
    }
    Ok(objects)
}

/// A directory of Ludwig's own, gone when it is dropped.
fn private_dir() -> Result<tempfile::TempDir, CheckoutError> {
    let dir = tempfile::Builder::new().prefix("ludwig-export-").tempdir();
    dir.map_err(|e| CheckoutError::Write(e.to_string()))
}

fn write_all(dir: &Path, files: &[(Entry, Vec<u8>)]) -> Result<(), CheckoutError> {
    for (entry, bytes) in files {
        let executable = entry.mode == "100755";
        let written = write(dir, &entry.path, bytes, executable);
        written.map_err(|e| CheckoutError::Write(e.to_string()))?;
    }
    Ok(())
}

/// Every file and directory of `from` into `to`, which is there: Ludwig's own, so there are
/// no links in it, and none is followed.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let (from, to) = (entry.path(), to.join(entry.file_name()));
        if kind.is_dir() {
            fs::create_dir(&to)?;
            copy(&from, &to)?;
        } else if kind.is_file() {
            fs::copy(&from, &to)?;
        } else {
            return Err(io::Error::other(format!("{} is no file", from.display())));
        }
    }
    Ok(())
}

/// The id that git gives an object of this kind that holds `bytes`, in a repo whose ids
/// are `length` digits long: SHA-1, or SHA-256.
fn object_id(kind: &str, bytes: &[u8], length: usize) -> String {
    hex(&object_hash(kind, bytes, length))
}

fn object_hash(kind: &str, bytes: &[u8], length: usize) -> Vec<u8> {
    let header = format!("{kind} {}\0", bytes.len());
    match length {
        64 => {
            use sha2::Digest;
            let mut hash = sha2::Sha256::new();
            hash.update(header.as_bytes());
            hash.update(bytes);
            hash.finalize().to_vec()
        }
        _ => {
            use sha1::Digest;
            let mut hash = sha1::Sha1::new();
            hash.update(header.as_bytes());
            hash.update(bytes);
            hash.finalize().to_vec()
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The id of the tree that git would make of the files, each where its path says.
fn tree_id(files: &[(Entry, Vec<u8>)], length: usize) -> Result<TreeId, CheckoutError> {
    let mut top = Dir::default();
    for (entry, _) in files {
        top.put(entry);
    }
    let id = hex(&top.hash(length));
    id.parse()
        .map_err(|e: crate::BadTreeId| CheckoutError::Git(e.to_string()))
}

/// One line of `git ls-tree -z`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    mode: String,
    kind: String,
    oid: String,
    path: String,
}

impl Entry {
    /// Whether an export may have it: a plain file, under a plain name.
    fn as_file(&self) -> Result<(), CheckoutError> {
        let refused = |why: &str| Err(CheckoutError::Refused(format!("{}: {why}", self.path)));
        if !plain_path(self.path.as_bytes()) {
            return refused("no name that an export may have");
        }
        let hex = self.oid.bytes().all(|b| b.is_ascii_hexdigit());
        if !hex || !matches!(self.oid.len(), 40 | 64) {
            return refused("no id that git gives");
        }
        match (&*self.mode, &*self.kind) {
            ("100644" | "100755", "blob") => Ok(()),
            ("120000", _) => refused("a symbolic link, which an errand is not given"),
            ("160000", _) => refused("a submodule, which an errand is not given"),
            _ => refused("not a plain file"),
        }
    }
}

fn entries(listing: &[u8]) -> Result<Vec<Entry>, CheckoutError> {
    let lines = listing.split(|&b| b == 0).filter(|line| !line.is_empty());
    let entry = |line: &[u8]| {
        let line = std::str::from_utf8(line).ok()?;
        let (head, path) = line.split_once('\t')?;
        let mut head = head.split(' ');
        let (mode, kind, oid) = (head.next()?, head.next()?, head.next()?);
        let hex = oid.bytes().all(|b| b.is_ascii_hexdigit());
        let fine = hex && head.next().is_none() && mode.bytes().all(|b| b.is_ascii_digit());
        fine.then(|| Entry {
            mode: mode.into(),
            kind: kind.into(),
            oid: oid.into(),
            path: path.into(),
        })
    };
    let entries = lines.map(|line| entry(line).ok_or(()));
    let refused = |()| CheckoutError::Refused("git listed a name that isn't UTF-8".into());
    entries.collect::<Result<_, _>>().map_err(refused)
}

/// The tree that the files make.
#[derive(Default)]
struct Dir(BTreeMap<String, Node>);

enum Node {
    File { mode: String, oid: String },
    Dir(Dir),
}

impl Dir {
    fn put(&mut self, entry: &Entry) {
        let mut parts = entry.path.split('/').peekable();
        let mut dir = self;
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                let file = Node::File {
                    mode: entry.mode.clone(),
                    oid: entry.oid.clone(),
                };
                dir.0.insert(part.to_owned(), file);
                return;
            }
            let node = dir.0.entry(part.to_owned());
            let node = node.or_insert_with(|| Node::Dir(Dir::default()));
            match node {
                Node::Dir(inner) => dir = inner,
                // git never lists a file with files below it.
                Node::File { .. } => return,
            }
        }
    }

    /// As git hashes a tree: its entries in git's order, where a directory's name counts
    /// as if it ended with a slash.
    fn hash(&self, length: usize) -> Vec<u8> {
        let mut entries: Vec<(Vec<u8>, Vec<u8>)> = self
            .0
            .iter()
            .map(|(name, node)| {
                let (mode, raw, key) = match node {
                    Node::File { mode, oid } => (mode.as_str(), unhex(oid), name.clone()),
                    Node::Dir(dir) => ("40000", dir.hash(length), format!("{name}/")),
                };
                let mut bytes = format!("{mode} {name}\0").into_bytes();
                bytes.extend(raw);
                (key.into_bytes(), bytes)
            })
            .collect();
        entries.sort();
        let body: Vec<u8> = entries.into_iter().flat_map(|(_, bytes)| bytes).collect();
        object_hash("tree", &body, length)
    }
}

fn unhex(hex: &str) -> Vec<u8> {
    let digit = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
    hex.as_bytes()
        .chunks(2)
        .map(|pair| digit(pair[0]) << 4 | digit(*pair.get(1).unwrap_or(&b'0')))
        .collect()
}

/// A file of the export, in directories that only this makes: none of it follows a link.
fn write(root: &Path, path: &str, bytes: &[u8], executable: bool) -> io::Result<()> {
    let mut at = root.to_owned();
    let parts: Vec<&str> = path.split('/').collect();
    let (name, dirs) = parts.split_last().ok_or(io::ErrorKind::InvalidInput)?;
    for dir in dirs {
        at.push(dir);
        match fs::symlink_metadata(&at) {
            Ok(found) if found.is_dir() => {}
            Ok(_) => return Err(io::Error::other(format!("{path} is below a file"))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(&at)?,
            Err(e) => return Err(e),
        }
    }
    at.push(name);
    let mode = if executable { 0o755 } else { 0o644 };
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&at)?;
    file.write_all(bytes)
}

#[cfg(test)]
mod tests;
