//! Which repo a directory is in.

use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use bus::RepoName;
use program::{CallError, call};

/// It takes milliseconds, unless the directory is on a disk that doesn't answer.
const ANSWER_LIMIT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum NameError {
    #[error("cannot run git to find out which repo this is: {0}")]
    NoGit(io::Error),
    #[error("git cannot tell which repo this is: {0}")]
    Git(String),
    #[error("{} has no name that can be a repo's: a repo is named after its directory", .0.display())]
    NoName(PathBuf),
}

/// The repo's name, the same for all its worktrees and subdirectories. Outside git, the
/// directory's own name.
pub fn repo_of(dir: &Path) -> Result<RepoName, NameError> {
    let mut git = git_in(dir);
    git.args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        // Git's messages are matched below.
        .env("LC_ALL", "C");
    let name = match call(&mut git, ANSWER_LIMIT) {
        Ok(printed) => name_from(Path::new(printed.strip_suffix('\n').unwrap_or(&printed))),
        Err(CallError::Failed { why, .. }) if is_outside_git(&why) => last_part(dir),
        Err(CallError::Failed { why, .. }) => return Err(NameError::Git(why)),
        Err(CallError::NotRun { cause, .. }) => return Err(NameError::NoGit(cause)),
        Err(e @ (CallError::TimedOut { .. } | CallError::TooLong { .. })) => {
            return Err(NameError::Git(e.to_string()));
        }
    };
    name.parse().map_err(|_| NameError::NoName(dir.to_owned()))
}

/// Git, for the repo that `dir` is in. Git tells the programs it runs, such as hooks, which
/// repo to use, and that would go before the directory.
fn git_in(dir: &Path) -> Command {
    let mut git = Command::new("git");
    // Git enters it, and not the process that starts git: that one could hang for good.
    git.arg("-C").arg(dir);
    let inherited = std::env::vars_os().map(|(name, _)| name);
    for name in inherited.filter(|name| name.as_bytes().starts_with(b"GIT_")) {
        git.env_remove(name);
    }
    git
}

/// A repo's name from its common git directory. `.git` and `.bare` are inside the
/// directory that it is named after. A bare repo is that directory, and so is a
/// submodule's git directory, `.git/modules/<name>` in the repo around it.
fn name_from(git_dir: &Path) -> String {
    let own = last_part(git_dir);
    if own.starts_with('.') {
        return git_dir.parent().map(last_part).unwrap_or_default();
    }
    own.strip_suffix(".git").unwrap_or(&own).to_owned()
}

fn last_part(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// A worktree whose main checkout is gone is "not a git repository" too, but then git
/// names the directory it misses instead of the parents it looked in.
fn is_outside_git(error: &str) -> bool {
    error.starts_with("fatal: not a git repository (or any ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let status = git_in(dir)
            .args(["-c", "user.name=Nannette", "-c", "user.email=n@example.com"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap();
        assert!(status.status.success(), "{status:?}");
    }

    fn name_of(dir: &Path) -> String {
        repo_of(dir).unwrap().to_string()
    }

    #[test]
    fn every_checkout_and_subdirectory_has_the_main_checkouts_name() {
        let root = tempfile::tempdir().unwrap();
        let main = root.path().join("ludwig");
        let sub = main.join("components/bus");
        std::fs::create_dir_all(&sub).unwrap();
        git(&main, &["init", "--quiet"]);
        git(&main, &["commit", "--quiet", "--allow-empty", "-m", "x"]);
        git(&main, &["worktree", "add", "--quiet", "../agent-1"]);
        let worktree = root.path().join("agent-1");
        for dir in [&main, &sub, &worktree] {
            assert_eq!(name_of(dir), "ludwig", "{}", dir.display());
        }

        std::fs::remove_dir_all(&main).unwrap();
        let orphan = repo_of(&worktree);
        assert!(matches!(orphan, Err(NameError::Git(_))), "{orphan:?}");
    }

    #[test]
    fn a_submodule_has_its_own_name() {
        let root = tempfile::tempdir().unwrap();
        for name in ["ludwig", "utsikt"] {
            let dir = root.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            git(&dir, &["init", "--quiet"]);
            git(&dir, &["commit", "--quiet", "--allow-empty", "-m", "x"]);
        }
        let main = root.path().join("ludwig");
        let allowed = ["-c", "protocol.file.allow=always"];
        let add = ["submodule", "--quiet", "add", "../utsikt", "libs/view"];
        git(&main, &[&allowed[..], &add].concat());
        assert_eq!(name_of(&main.join("libs/view")), "view");
        assert_eq!(name_of(&main), "ludwig");
    }

    #[test]
    fn a_bare_repo_names_itself_and_its_worktrees() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        std::fs::create_dir(&source).unwrap();
        git(&source, &["init", "--quiet"]);
        git(&source, &["commit", "--quiet", "--allow-empty", "-m", "x"]);
        for (bare, name) in [
            ("ludwig.git", "ludwig"),
            ("mdma", "mdma"),
            ("beacon/.bare", "beacon"),
        ] {
            let bare = root.path().join(bare);
            let worktree = root.path().join(format!("{name}-worktree"));
            let [from, to] = [&source, &bare].map(|p| p.to_str().unwrap());
            git(&source, &["clone", "--quiet", "--bare", from, to]);
            let add = ["worktree", "add", "--quiet", "-b", "x"];
            git(&bare, &[&add[..], &[worktree.to_str().unwrap()]].concat());
            assert_eq!(name_of(&bare), name);
            assert_eq!(name_of(&worktree), name);
        }
    }

    #[test]
    fn outside_git_the_directory_names_itself() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("notes");
        std::fs::create_dir(&dir).unwrap();
        assert_eq!(name_of(&dir), "notes");
        assert!(matches!(repo_of(Path::new("/")), Err(NameError::NoName(_))));
    }
}
