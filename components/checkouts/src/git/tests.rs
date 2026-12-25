use super::*;

/// A repo of its own, with `develop` where the test says, and Ludwig's store beside it.
struct Repo {
    dir: tempfile::TempDir,
    store: tempfile::TempDir,
}

impl Repo {
    fn new() -> Self {
        let repo = Self {
            dir: tempfile::tempdir().unwrap(),
            store: tempfile::tempdir().unwrap(),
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

    fn git(&self) -> GitCheckouts {
        GitCheckouts::unboxed(self.store.path().join("trees"))
    }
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
    fs::write(repo.path().join("justfile"), "edited:\n").unwrap();
    fs::write(repo.path().join("infra/new.tf"), "new\n").unwrap();
    let git = repo.git();
    let listed = paths(&["justfile", "infra"]);
    let tree = git.tree(repo.path(), &develop(), &listed).unwrap();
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

    repo.sh("git checkout -q -- justfile && rm infra/new.tf");
    repo.commit(&[("src/secret.rs", "y\n")]);
    assert_eq!(git.tree(repo.path(), &develop(), &listed).unwrap(), tree);
    repo.commit(&[("infra/openstack/main.tf", "b\n")]);
    let changed = git.tree(repo.path(), &develop(), &listed).unwrap();
    assert_ne!(changed, tree);
    let diff = git.diff(repo.path(), Some(&tree), &changed).unwrap();
    assert!(diff.text.contains("-a\n+b\n"), "{}", diff.text);
    let whole = git.diff(repo.path(), None, &changed).unwrap();
    assert!(whole.text.contains("+plan:"), "{}", whole.text);
    assert!(!whole.text.contains("secret"), "{}", whole.text);
}

#[test]
fn the_tree_is_the_one_git_makes() {
    let repo = Repo::new();
    repo.commit(&[
        ("justfile", "plan:\n"),
        ("infra/a-b/x.tf", "a\n"),
        ("infra/a/y.tf", "b\n"),
        ("infra/a.tf", "c\n"),
    ]);
    repo.sh("chmod +x justfile && git commit -qam x");
    let tree = repo
        .git()
        .tree(repo.path(), &develop(), &paths(&["justfile", "infra"]))
        .unwrap();
    assert_eq!(
        tree.as_str(),
        repo.sh("git rev-parse develop^{tree}").trim()
    );
}

#[test]
fn the_kept_files_outlast_what_git_keeps() {
    let repo = Repo::new();
    repo.commit(&[("justfile", "approved\n")]);
    let git = repo.git();
    let approved = git
        .tree(repo.path(), &develop(), &paths(&["justfile"]))
        .unwrap();
    // As a session could: its history rewritten, and its objects gone.
    repo.sh("rm -rf .git && git init -q -b develop");
    repo.commit(&[("justfile", "new\n")]);
    let new = git
        .tree(repo.path(), &develop(), &paths(&["justfile"]))
        .unwrap();
    let diff = git.diff(repo.path(), Some(&approved), &new).unwrap();
    assert!(diff.text.contains("-approved\n+new\n"), "{}", diff.text);
    let export = git.export(repo.path(), &approved).unwrap();
    assert_eq!(
        read(export.path()),
        [("justfile".into(), "approved\n".into())]
    );
    let unknown: TreeId = "4b825dc642cb6eb9a060e54bf8d69288fbee4904".parse().unwrap();
    let error = git.export(repo.path(), &unknown).unwrap_err();
    assert_eq!(error, CheckoutError::Gone(unknown));
}

#[test]
fn a_nested_path_keeps_its_place_and_nothing_beside_it() {
    let repo = Repo::new();
    repo.commit(&[
        ("infra/openstack/main.tf", "a\n"),
        ("infra/other/x.tf", "x\n"),
        ("justfile", "j\n"),
    ]);
    let git = repo.git();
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
fn what_is_not_there_or_not_a_text_file_is_refused() {
    let repo = Repo::new();
    repo.commit(&[("justfile", "j\n")]);
    let git = repo.git();
    let error = git.tree(repo.path(), &"main".parse().unwrap(), &paths(&["justfile"]));
    assert_eq!(error.unwrap_err().to_string(), "there is no branch main");
    let error = git.tree(repo.path(), &develop(), &paths(&["infra"]));
    assert_eq!(error.unwrap_err().to_string(), "infra is not on develop");
    repo.sh("printf 'echo hi\\0\\n' > run.sh && git add run.sh && git commit -qm nul");
    let error = git.tree(repo.path(), &develop(), &paths(&["run.sh"]));
    assert_eq!(
        error.unwrap_err().to_string(),
        "run.sh: not text, so the operator couldn't read what runs"
    );
    repo.sh("printf '\\377\\n' > latin && git add latin && git commit -qm latin");
    let error = git.tree(repo.path(), &develop(), &paths(&["latin"]));
    assert!(
        error
            .unwrap_err()
            .to_string()
            .starts_with("latin: not text")
    );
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
fn settings_that_could_fetch_or_read_elsewhere_are_refused() {
    let list = |pairs: &[(&str, &str)]| -> Vec<u8> {
        let lines = pairs.iter().map(|(k, v)| format!("{k}\n{v}\0"));
        lines.collect::<String>().into_bytes()
    };
    let fine = [
        ("core.repositoryformatversion", "0"),
        ("core.bare", "false"),
        ("remote.origin.url", "git@github.com:n/x.git"),
        ("extensions.objectformat", "sha256"),
        ("core.repositoryformatversion", "1"),
    ];
    assert_eq!(settings(&list(&fine)), Ok(()));
    for key in [
        ("extensions.partialclone", "origin"),
        ("extensions.worktreeconfig", "true"),
        ("extensions.objectformat", "md5"),
        ("remote.origin.promisor", "true"),
        ("remote.x.y.partialclonefilter", "blob:none"),
        ("include.path", "/elsewhere"),
        ("includeif.gitdir:/x.path", "/elsewhere"),
        ("core.repositoryformatversion", "2"),
    ] {
        let error = settings(&list(&[key])).unwrap_err().to_string();
        assert!(
            error.starts_with(&format!(".git/config: {}", key.0)),
            "{error}"
        );
    }
}

#[test]
fn a_repo_whose_settings_would_fetch_a_missing_object_runs_nothing() {
    let repo = Repo::new();
    repo.commit(&[("justfile", "j\n")]);
    let mark = repo.store.path().join("ran");
    let oid = repo.sh("git rev-parse develop:justfile");
    let oid = oid.trim();
    repo.sh(&format!(
        "git config extensions.partialClone origin && \
         git config remote.origin.promisor true && \
         git config remote.origin.url 'ext::sh -c touch% {0}' && \
         git config remote.origin.uploadpack 'touch {0}; false' && \
         git config protocol.ext.allow always && \
         git config credential.helper '!touch {0}' && \
         rm .git/objects/{1}/{2}",
        mark.display(),
        &oid[..2],
        &oid[2..]
    ));
    let error = repo
        .git()
        .tree(repo.path(), &develop(), &paths(&["justfile"]));
    let error = error.unwrap_err().to_string();
    assert!(
        error.starts_with(".git/config: extensions.partialclone"),
        "{error}"
    );
    assert!(!mark.exists(), "a setting of the repo's ran a program");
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
    let git = repo.git();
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
fn an_object_that_a_session_changed_is_never_kept() {
    let repo = Repo::new();
    repo.commit(&[("justfile", "approved\n")]);
    let oid = repo.sh("git rev-parse develop:justfile");
    let oid = oid.trim();
    let other = repo.sh("printf 'swapped\\n' | git hash-object -w --stdin");
    let file = |oid: &str| {
        repo.path()
            .join(format!(".git/objects/{}/{}", &oid[..2], &oid[2..]))
    };
    fs::set_permissions(file(oid), Permissions::from_mode(0o644)).unwrap();
    fs::copy(file(other.trim()), file(oid)).unwrap();
    assert_eq!(
        repo.sh(&format!("git cat-file blob {oid}")),
        "swapped\n",
        "git reads it"
    );
    let error = repo
        .git()
        .tree(repo.path(), &develop(), &paths(&["justfile"]));
    let error = error.unwrap_err().to_string();
    assert!(
        error.starts_with("justfile: what .git holds for it is not what git made"),
        "{error}"
    );
}

#[test]
fn a_replaced_object_is_never_what_is_kept() {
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
    let git = repo.git();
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

#[test]
fn git_reads_the_git_that_was_checked_never_one_put_in_its_place() {
    let repo = Repo::new();
    repo.commit(&[("justfile", "ours\n")]);
    let other = Repo::new();
    other.commit(&[("justfile", "theirs\n")]);
    let git = repo.git();
    let opened = git.open(repo.path()).unwrap();
    // As a session could, after the check and before git reads it.
    fs::rename(repo.path().join(".git"), repo.path().join("moved")).unwrap();
    std::os::unix::fs::symlink(other.path().join(".git"), repo.path().join(".git")).unwrap();
    let error = git.ask(&opened, &["cat-file", "blob", "develop:justfile"], &[]);
    let error = error.unwrap_err().to_string();
    assert!(
        error.ends_with(".git is not the .git that Ludwig checked"),
        "{error}"
    );
    let error = git.tree(repo.path(), &develop(), &paths(&["justfile"]));
    assert_eq!(
        error.unwrap_err().to_string(),
        format!(
            "{} has no .git directory of its own: .git is no directory",
            repo.path().display()
        )
    );
}
