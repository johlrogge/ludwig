//! The trees of a repo's own `.git`, read with git's plumbing alone. A session writes
//! there, so git runs with no setting of its that runs a program, replaces an object or
//! reads another repo's: the operator's and the system's settings are left out, and those
//! of the repo that would are overridden or refused.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use program::{CallError, Program, call_with};

use crate::{
    Branch, CheckoutError, Checkouts, Diff, Export, MOST_FILES, RepoPath, TreeId, plain_path,
};

/// How long git may take for one step.
const LIMIT: Duration = Duration::from_secs(30);

/// What in a repo's `.git` would have git read another repo's objects.
const ELSEWHERE: [&str; 3] = [
    "commondir",
    "objects/info/alternates",
    "objects/info/http-alternates",
];

/// Settings of the repo's that are overridden: none of them runs anything, cleans up or
/// takes the place of an object.
const OVERRIDES: [&str; 8] = [
    "core.fsmonitor=false",
    "core.hooksPath=/dev/null",
    "core.attributesFile=/dev/null",
    "core.bare=true",
    "core.quotePath=false",
    "gc.auto=0",
    "maintenance.auto=false",
    "diff.external=",
];

pub struct GitCheckouts {
    git: Program,
}

impl GitCheckouts {
    pub fn new(git: Program) -> Self {
        Self { git }
    }

    /// With the `git` on the daemon's `PATH`.
    pub fn find(path: &std::ffi::OsStr) -> Self {
        Self::new(Program::find("git", path))
    }

    fn git(&self, repo: &Path) -> Result<Command, CheckoutError> {
        let git = self
            .git
            .path()
            .map_err(|e| CheckoutError::Git(e.to_string()))?;
        let dir = repo.join(".git");
        let no_repo = |why: String| CheckoutError::NoRepo {
            repo: repo.to_owned(),
            why,
        };
        match fs::symlink_metadata(&dir) {
            Ok(found) if found.is_dir() => {}
            Ok(_) => return Err(no_repo(".git is no directory".into())),
            Err(e) => return Err(no_repo(e.to_string())),
        }
        for file in ELSEWHERE {
            if fs::symlink_metadata(dir.join(file)).is_ok() {
                return Err(no_repo(format!(
                    ".git/{file} would have git read another repo's files"
                )));
            }
        }
        let mut command = Command::new(git);
        command.env_clear();
        for (name, value) in [
            ("LANG", "C"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_ATTR_NOSYSTEM", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GIT_OPTIONAL_LOCKS", "0"),
            ("GIT_NO_REPLACE_OBJECTS", "1"),
        ] {
            command.env(name, value);
        }
        let mut git_dir = OsString::from("--git-dir=");
        git_dir.push(&dir);
        command.arg(git_dir);
        command.args(["--literal-pathspecs", "--no-replace-objects"]);
        for setting in OVERRIDES {
            command.args(["-c", setting]);
        }
        Ok(command)
    }

    fn ask(&self, repo: &Path, args: &[&str], input: &[u8]) -> Result<Vec<u8>, CheckoutError> {
        let mut git = self.git(repo)?;
        git.args(args);
        let failed = |e: CallError| CheckoutError::Git(e.to_string());
        call_with(&mut git, input, LIMIT)
            .map(|output| output.to_vec())
            .map_err(failed)
    }

    /// The files of `tree`, all of it, each a plain file that an export may have, with
    /// what it holds. Nothing in the repo's objects is taken on trust, as a session can
    /// write them: what each file holds must hash to its id, and the listing must make
    /// `tree` again.
    fn verified(&self, repo: &Path, tree: &TreeId) -> Result<Vec<(Entry, Vec<u8>)>, CheckoutError> {
        let args = ["ls-tree", "-r", "-z", "--full-tree", tree.as_str()];
        let entries = entries(&self.ask(repo, &args, &[])?)?;
        if entries.len() > MOST_FILES {
            return Err(CheckoutError::Refused(format!(
                "the listed paths have {} files, more than the {MOST_FILES} an errand may have",
                entries.len()
            )));
        }
        entries.iter().try_for_each(Entry::as_file)?;
        let changed = || {
            CheckoutError::Refused(format!(
                "the repo's objects of tree {tree} are not what git made: they were changed"
            ))
        };
        let mut top = Dir::default();
        let mut files = Vec::new();
        for entry in entries {
            let bytes = self.ask(repo, &["cat-file", "blob", &entry.oid], &[])?;
            if object_id("blob", &bytes, entry.oid.len()) != entry.oid {
                return Err(changed());
            }
            top.put(entry.clone());
            files.push((entry, bytes));
        }
        match self.make(repo, &top)? == tree.as_str() {
            true => Ok(files),
            false => Err(changed()),
        }
    }

    /// A tree of `dir`, written into the repo's objects.
    fn make(&self, repo: &Path, dir: &Dir) -> Result<String, CheckoutError> {
        let mut input = Vec::new();
        for (name, node) in &dir.0 {
            let (mode, kind, oid) = match node {
                Node::Leaf(entry) => (entry.mode.clone(), entry.kind.clone(), entry.oid.clone()),
                Node::Dir(inner) => ("040000".into(), "tree".into(), self.make(repo, inner)?),
            };
            input.extend_from_slice(format!("{mode} {kind} {oid}\t{name}\0").as_bytes());
        }
        let made = self.ask(repo, &["mktree", "-z"], &input)?;
        Ok(String::from_utf8_lossy(&made).trim().to_owned())
    }
}

impl Checkouts for GitCheckouts {
    fn tree(
        &self,
        repo: &Path,
        branch: &Branch,
        paths: &[RepoPath],
    ) -> Result<TreeId, CheckoutError> {
        let tip = format!("refs/heads/{branch}^{{commit}}");
        let verify = ["rev-parse", "--verify", "--quiet", "--end-of-options", &tip];
        let commit = match self.ask(repo, &verify, &[]) {
            Err(CheckoutError::Git(_)) => Err(CheckoutError::NoBranch(branch.clone())),
            asked => asked,
        }?;
        let commit = String::from_utf8_lossy(&commit).trim().to_owned();
        let mut found = Vec::new();
        for path in paths {
            let args = ["ls-tree", "-z", "--full-tree", &commit, "--", path.as_str()];
            let listing = self.ask(repo, &args, &[])?;
            let entry = entries(&listing)?
                .into_iter()
                .find(|e| e.path == path.as_str());
            let (path, branch) = (path.clone(), branch.clone());
            found.push(entry.ok_or(CheckoutError::NoPath { path, branch })?);
        }
        // Outer ones first, so that what is in one listed path and named again is in once.
        found.sort_by_key(|entry| entry.path.matches('/').count());
        let mut top = Dir::default();
        found.into_iter().for_each(|entry| top.put(entry));
        let tree = self.make(repo, &top)?;
        let tree: TreeId = tree
            .parse()
            .map_err(|e: crate::BadTreeId| CheckoutError::Git(e.to_string()))?;
        self.verified(repo, &tree)?;
        Ok(tree)
    }

    fn export(&self, repo: &Path, tree: &TreeId) -> Result<Export, CheckoutError> {
        let files = self.verified(repo, tree)?;
        let dir = private_dir()?;
        write_all(dir.path(), &files)?;
        Ok(Export {
            path: dir.path().to_owned(),
            _dir: Some(dir),
        })
    }

    /// From files that were checked as an export's are, written out where only Ludwig
    /// sees them: never what the repo's objects say when git reads them again.
    fn diff(&self, repo: &Path, from: Option<&TreeId>, to: &TreeId) -> Result<Diff, CheckoutError> {
        let old = from.map(|from| self.verified(repo, from)).transpose()?;
        let new = self.verified(repo, to)?;
        let dir = private_dir()?;
        let written = |e: io::Error| CheckoutError::Write(e.to_string());
        let [a, b] = ["a", "b"].map(|side| dir.path().join(side));
        for side in [&a, &b] {
            fs::create_dir(side).map_err(written)?;
        }
        write_all(&a, &old.unwrap_or_default())?;
        write_all(&b, &new)?;
        let git = self
            .git
            .path()
            .map_err(|e| CheckoutError::Git(e.to_string()))?;
        let mut command = Command::new(git);
        command.env_clear().current_dir(dir.path());
        for (name, value) in [
            ("LANG", "C"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_ATTR_NOSYSTEM", "1"),
        ] {
            command.env(name, value);
        }
        // Not in any repo, so that no repo's settings count.
        command.env("GIT_CEILING_DIRECTORIES", dir.path());
        command.args(["-c", "core.attributesFile=/dev/null", "diff", "--no-index"]);
        command.args([
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
        ]);
        command.args(["--no-prefix", "--", "a", "b"]);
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

/// The id that git gives an object of this kind that holds `bytes`, in a repo whose ids
/// are `length` digits long: SHA-1, or SHA-256.
fn object_id(kind: &str, bytes: &[u8], length: usize) -> String {
    let header = format!("{kind} {}\0", bytes.len());
    let digest: Vec<u8> = match length {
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
    };
    digest.iter().map(|b| format!("{b:02x}")).collect()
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

/// The tree that is made of the listed paths.
#[derive(Default)]
struct Dir(BTreeMap<String, Node>);

enum Node {
    Leaf(Entry),
    Dir(Dir),
}

impl Dir {
    /// Put the entry where its path says, unless a listed path above it has it already.
    fn put(&mut self, entry: Entry) {
        let path = entry.path.clone();
        let mut parts = path.split('/').peekable();
        let mut dir = self;
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                dir.0.entry(part.to_owned()).or_insert(Node::Leaf(entry));
                return;
            }
            let node = dir
                .0
                .entry(part.to_owned())
                .or_insert(Node::Dir(Dir::default()));
            match node {
                Node::Dir(inner) => dir = inner,
                Node::Leaf(_) => return,
            }
        }
    }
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
mod tests {
    use super::*;

    /// A repo of its own, with `develop` where the test says.
    struct Repo {
        dir: tempfile::TempDir,
    }

    impl Repo {
        fn new() -> Self {
            let repo = Self {
                dir: tempfile::tempdir().unwrap(),
            };
            repo.sh("git init -q -b develop");
            repo
        }

        fn sh(&self, script: &str) -> String {
            let output = Command::new("/bin/sh")
                .args(["-c", script])
                .current_dir(self.dir.path())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_AUTHOR_NAME", "n")
                .env("GIT_AUTHOR_EMAIL", "n@example.com")
                .env("GIT_COMMITTER_NAME", "n")
                .env("GIT_COMMITTER_EMAIL", "n@example.com")
                .output()
                .unwrap();
            assert!(output.status.success(), "{script}: {output:?}");
            String::from_utf8(output.stdout).unwrap()
        }

        fn commit(&self, files: &[(&str, &str)]) {
            for (path, text) in files {
                let file = self.dir.path().join(path);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, text).unwrap();
            }
            self.sh("git add -A && git commit -qm change");
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }
    }

    fn git() -> GitCheckouts {
        GitCheckouts::find(&std::env::var_os("PATH").unwrap_or_default())
    }

    fn paths(paths: &[&str]) -> Vec<RepoPath> {
        paths.iter().map(|p| p.parse().unwrap()).collect()
    }

    fn develop() -> Branch {
        "develop".parse().unwrap()
    }

    /// Every file below `dir`, with what it says.
    fn read(dir: &Path) -> Vec<(String, String)> {
        let mut found = Vec::new();
        let mut todo = vec![dir.to_owned()];
        while let Some(at) = todo.pop() {
            for entry in fs::read_dir(&at).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    todo.push(path);
                } else {
                    let name = path.strip_prefix(dir).unwrap().display().to_string();
                    found.push((name, fs::read_to_string(&path).unwrap()));
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn only_the_listed_paths_of_the_branch_are_exported_never_the_working_tree() {
        let repo = Repo::new();
        repo.commit(&[
            ("justfile", "plan:\n"),
            ("infra/openstack/main.tf", "a\n"),
            ("src/secret.rs", "x\n"),
        ]);
        // Neither an edit nor a file that isn't committed counts.
        fs::write(repo.path().join("justfile"), "edited:\n").unwrap();
        fs::write(repo.path().join("infra/new.tf"), "new\n").unwrap();
        let git = git();
        let tree = git
            .tree(repo.path(), &develop(), &paths(&["justfile", "infra"]))
            .unwrap();
        let export = git.export(repo.path(), &tree).unwrap();
        assert_eq!(
            read(export.path()),
            [
                ("infra/openstack/main.tf".into(), "a\n".into()),
                ("justfile".into(), "plan:\n".into()),
            ]
        );
        let path = export.path().to_owned();
        drop(export);
        assert!(!path.exists(), "gone with the export");

        // A commit outside the paths leaves the tree as it was; one inside changes it.
        repo.sh("git checkout -q -- justfile && rm infra/new.tf");
        repo.commit(&[("src/secret.rs", "y\n")]);
        let again = git
            .tree(repo.path(), &develop(), &paths(&["justfile", "infra"]))
            .unwrap();
        assert_eq!(again, tree);
        repo.commit(&[("infra/openstack/main.tf", "b\n")]);
        let changed = git
            .tree(repo.path(), &develop(), &paths(&["justfile", "infra"]))
            .unwrap();
        assert_ne!(changed, tree);
        let diff = git.diff(repo.path(), Some(&tree), &changed).unwrap();
        assert!(diff.text.contains("-a\n+b\n"), "{}", diff.text);
        assert!(!diff.truncated);
        let whole = git.diff(repo.path(), None, &changed).unwrap();
        assert!(whole.text.contains("+plan:"), "{}", whole.text);
        assert!(!whole.text.contains("secret"), "{}", whole.text);
    }

    #[test]
    fn a_nested_path_keeps_its_place_and_nothing_beside_it() {
        let repo = Repo::new();
        repo.commit(&[
            ("infra/openstack/main.tf", "a\n"),
            ("infra/other/x.tf", "x\n"),
            ("justfile", "j\n"),
        ]);
        let git = git();
        let listed = paths(&["infra/openstack", "infra", "justfile"]);
        let whole = git.tree(repo.path(), &develop(), &listed).unwrap();
        let export = git.export(repo.path(), &whole).unwrap();
        assert_eq!(read(export.path()).len(), 3, "infra covers infra/openstack");
        let nested = git
            .tree(repo.path(), &develop(), &paths(&["infra/openstack"]))
            .unwrap();
        let export = git.export(repo.path(), &nested).unwrap();
        assert_eq!(
            read(export.path()),
            [("infra/openstack/main.tf".into(), "a\n".into())]
        );
    }

    #[test]
    fn what_is_not_there_or_not_a_plain_file_is_refused() {
        let repo = Repo::new();
        repo.commit(&[("justfile", "j\n")]);
        let git = git();
        let error = git.tree(repo.path(), &"main".parse().unwrap(), &paths(&["justfile"]));
        assert_eq!(error.unwrap_err().to_string(), "there is no branch main");
        let error = git.tree(repo.path(), &develop(), &paths(&["infra"]));
        assert_eq!(error.unwrap_err().to_string(), "infra is not on develop");
        repo.sh("ln -s /etc/passwd infra && git add infra && git commit -qm link");
        let error = git.tree(repo.path(), &develop(), &paths(&["infra"]));
        assert_eq!(
            error.unwrap_err().to_string(),
            "infra: a symbolic link, which an errand is not given"
        );
        fs::write(
            repo.path().join(".git/objects/info/alternates"),
            "/elsewhere\n",
        )
        .unwrap();
        let error = git.tree(repo.path(), &develop(), &paths(&["justfile"]));
        let error = error.unwrap_err().to_string();
        assert!(
            error.ends_with("would have git read another repo's files"),
            "{error}"
        );
    }

    #[test]
    fn the_repos_settings_run_nothing() {
        let repo = Repo::new();
        repo.commit(&[("justfile", "j\n"), (".gitattributes", "* diff=evil\n")]);
        let mark = repo.path().join("ran");
        repo.sh(&format!(
            "git config core.fsmonitor 'touch {0}' && git config diff.external 'touch {0}' && \
             git config diff.evil.textconv 'touch {0}' && git config core.hooksPath /nowhere",
            mark.display()
        ));
        let git = git();
        let first = git
            .tree(repo.path(), &develop(), &paths(&["justfile"]))
            .unwrap();
        repo.commit(&[("justfile", "k\n")]);
        // git's own commit ran them, and git's plumbing must not.
        let _ = fs::remove_file(&mark);
        let second = git
            .tree(repo.path(), &develop(), &paths(&["justfile"]))
            .unwrap();
        git.diff(repo.path(), Some(&first), &second).unwrap();
        git.export(repo.path(), &second).unwrap();
        assert!(!mark.exists(), "a setting of the repo's ran a program");
    }

    #[test]
    fn an_object_that_a_session_changed_is_never_exported_nor_shown() {
        let repo = Repo::new();
        repo.commit(&[("justfile", "approved\n")]);
        let git = git();
        let tree = git
            .tree(repo.path(), &develop(), &paths(&["justfile"]))
            .unwrap();
        // The file of the object, with other text in it, as a session could write it.
        let oid = repo.sh("git rev-parse develop:justfile");
        let oid = oid.trim();
        let other = repo.sh("printf 'swapped\\n' | git hash-object -w --stdin");
        let file = |oid: &str| {
            repo.path()
                .join(format!(".git/objects/{}/{}", &oid[..2], &oid[2..]))
        };
        let mut permissions = fs::metadata(file(oid)).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o644);
        fs::set_permissions(file(oid), permissions).unwrap();
        fs::copy(file(other.trim()), file(oid)).unwrap();
        assert_eq!(
            repo.sh(&format!("git cat-file blob {oid}")),
            "swapped\n",
            "git reads it"
        );
        let changed = "the repo's objects of tree";
        let error = git.export(repo.path(), &tree).unwrap_err().to_string();
        assert!(error.starts_with(changed), "{error}");
        let error = git.diff(repo.path(), None, &tree).unwrap_err().to_string();
        assert!(error.starts_with(changed), "{error}");
    }

    #[test]
    fn a_replaced_object_is_never_what_is_exported() {
        let repo = Repo::new();
        repo.commit(&[("justfile", "approved\n")]);
        let other = repo.sh("printf 'swapped\\n' | git hash-object -w --stdin");
        repo.sh(&format!(
            "git replace $(git rev-parse develop:justfile) {}",
            other.trim()
        ));
        assert_eq!(
            repo.sh("git show develop:justfile"),
            "swapped\n",
            "git itself swaps it"
        );
        let git = git();
        let tree = git
            .tree(repo.path(), &develop(), &paths(&["justfile"]))
            .unwrap();
        let export = git.export(repo.path(), &tree).unwrap();
        assert_eq!(
            read(export.path()),
            [("justfile".into(), "approved\n".into())]
        );
    }

    #[test]
    fn an_export_never_writes_outside_itself() {
        let root = tempfile::tempdir().unwrap();
        write(root.path(), "a/b", b"x", false).unwrap();
        assert!(
            write(root.path(), "a/b/c", b"x", false).is_err(),
            "below a file"
        );
        assert!(write(root.path(), "a/b", b"x", false).is_err(), "twice");
        std::os::unix::fs::symlink("/tmp", root.path().join("l")).unwrap();
        assert!(
            write(root.path(), "l/x", b"x", false).is_err(),
            "through a link"
        );
    }
}
