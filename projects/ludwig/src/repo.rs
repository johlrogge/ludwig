//! Which repo a directory is in.

use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use bus::RepoName;

#[derive(Debug, thiserror::Error)]
pub enum RepoError {
    #[error("cannot run git to find out which repo this is: {0}")]
    NoGit(io::Error),
    #[error("git cannot tell which repo this is: {0}")]
    Git(String),
    #[error("{} has no name that can be a repo's: a repo is named after its directory", .0.display())]
    NoName(PathBuf),
}

/// The name of the directory that holds the repo's common git directory, so that every
/// worktree and subdirectory gives the main checkout's name. Outside git, the
/// directory's own name.
pub fn repo_of(dir: &Path) -> Result<RepoName, RepoError> {
    let output = Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(dir)
        // Git's messages are matched below.
        .env("LC_ALL", "C")
        .output()
        .map_err(RepoError::NoGit)?;
    let home = if output.status.success() {
        let git_dir = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
        let git_dir = Path::new(OsStr::from_bytes(git_dir));
        git_dir.parent().unwrap_or(git_dir)
    } else {
        let why = String::from_utf8_lossy(&output.stderr);
        if !is_outside_git(&why) {
            return Err(RepoError::Git(why.trim().to_owned()));
        }
        dir
    };
    let name = home.file_name().unwrap_or_default().to_string_lossy();
    name.parse().map_err(|_| RepoError::NoName(home.to_owned()))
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
        let status = Command::new("git")
            .args(["-c", "user.name=Nannette", "-c", "user.email=n@example.com"])
            .args(args)
            .current_dir(dir)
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
        assert!(matches!(orphan, Err(RepoError::Git(_))), "{orphan:?}");
    }

    #[test]
    fn outside_git_the_directory_names_itself() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("notes");
        std::fs::create_dir(&dir).unwrap();
        assert_eq!(name_of(&dir), "notes");
        assert!(matches!(repo_of(Path::new("/")), Err(RepoError::NoName(_))));
    }
}
