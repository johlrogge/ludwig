//! What an errand may run of a repo's own code: the files of a few listed paths at the tip
//! of a branch, as they are committed in the repo's `.git`, never as its working tree has
//! them. Their tree is what the operator approves, so a change to them, committed or not,
//! never runs unseen.
//!
//! A session writes to its repo's `.git`, so nothing there is trusted: Ludwig reads it with
//! git's plumbing only, with every setting that runs a program turned off, and writes the
//! files out itself, refusing every name that could lead out of the export.

mod git;
mod memory;

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::Deserialize;

pub use git::{Boxed, Boxer, GitBox, GitCheckouts, OpenGit};
pub use memory::MemoryCheckouts;

/// The most of a diff that the operator is shown.
pub const DIFF_CAP: usize = 64 << 10;

/// The most files that an export may have.
pub const MOST_FILES: usize = 2000;

/// A branch, as git names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct Branch(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "{0:?} is no branch: write letters, digits, '.', '_', '-' and '/' between parts, not \
     first a '-' or '.'"
)]
pub struct BadBranch(String);

impl TryFrom<String> for Branch {
    type Error = BadBranch;

    fn try_from(name: String) -> Result<Self, BadBranch> {
        let plain = |c: char| c.is_ascii_alphanumeric() || "._-/".contains(c);
        let parts_fine = name.split('/').all(|part| {
            !part.is_empty() && !part.starts_with(['.', '-']) && !part.ends_with(".lock")
        });
        let fine = (1..=200).contains(&name.len())
            && name.chars().all(plain)
            && parts_fine
            && !name.contains("..")
            && !name.ends_with('.');
        match fine {
            true => Ok(Self(name)),
            false => Err(BadBranch(name)),
        }
    }
}

impl FromStr for Branch {
    type Err = BadBranch;

    fn from_str(name: &str) -> Result<Self, BadBranch> {
        name.to_owned().try_into()
    }
}

impl fmt::Display for Branch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A path in a repo, relative to its top, as plain as git keeps it: parts that are neither
/// empty, `.`, `..` nor `.git`, of no control character, and not first a `-`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct RepoPath(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "{0:?} is no path in a repo: give one relative to its top, of parts that are neither \
     empty, '.', '..' nor '.git'"
)]
pub struct BadRepoPath(String);

impl TryFrom<String> for RepoPath {
    type Error = BadRepoPath;

    fn try_from(path: String) -> Result<Self, BadRepoPath> {
        match plain_path(path.as_bytes()) && path.len() <= 1000 {
            true => Ok(Self(path)),
            false => Err(BadRepoPath(path)),
        }
    }
}

impl FromStr for RepoPath {
    type Err = BadRepoPath;

    fn from_str(path: &str) -> Result<Self, BadRepoPath> {
        path.to_owned().try_into()
    }
}

impl RepoPath {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `other` is this path or below it.
    pub fn holds(&self, other: &RepoPath) -> bool {
        other.0 == self.0
            || other
                .0
                .strip_prefix(&self.0)
                .is_some_and(|rest| rest.starts_with('/'))
    }
}

impl fmt::Display for RepoPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether a path, as git lists it, is one that can be written below a directory and stay
/// there.
fn plain_path(path: &[u8]) -> bool {
    let part_fine = |part: &[u8]| {
        !part.is_empty()
            && part != b"."
            && part != b".."
            && !part.eq_ignore_ascii_case(b".git")
            && !part.iter().any(|b| b.is_ascii_control())
    };
    !path.is_empty() && !path.starts_with(b"-") && path.split(|&b| b == b'/').all(part_fine)
}

/// The id of a tree in git: what the operator approves, and what runs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TreeId(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is no tree id: 40 or 64 lowercase hex digits")]
pub struct BadTreeId(String);

impl FromStr for TreeId {
    type Err = BadTreeId;

    fn from_str(id: &str) -> Result<Self, BadTreeId> {
        let hex = id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        match hex && (id.len() == 40 || id.len() == 64) {
            true => Ok(Self(id.to_owned())),
            false => Err(BadTreeId(id.to_owned())),
        }
    }
}

impl TreeId {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Its first 12 digits, to show.
    pub fn short(&self) -> &str {
        &self.0[..12]
    }
}

impl fmt::Display for TreeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What changed between two trees, as `git diff` shows it, cut at [`DIFF_CAP`] bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub text: String,
    /// Whether there was more, which was cut.
    pub truncated: bool,
}

impl Diff {
    /// `text`, cut at the last line that fits in [`DIFF_CAP`] bytes.
    pub fn cut(text: &str) -> Self {
        if text.len() <= DIFF_CAP {
            return Self {
                text: text.to_owned(),
                truncated: false,
            };
        }
        let mut end = DIFF_CAP;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let end = text[..end].rfind('\n').map_or(end, |at| at + 1);
        Self {
            text: text[..end].to_owned(),
            truncated: true,
        }
    }
}

/// Why there is no tree, export or diff. It never holds what the files say.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CheckoutError {
    #[error("{} has no .git directory of its own: {why}", .repo.display())]
    NoRepo { repo: PathBuf, why: String },
    #[error("there is no branch {0}")]
    NoBranch(Branch),
    #[error("{path} is not on {branch}")]
    NoPath { path: RepoPath, branch: Branch },
    /// A name, a symbolic link or a submodule that an export can't have.
    #[error("{0}")]
    Refused(String),
    #[error("git failed: {0}")]
    Git(String),
    #[error("cannot write the export: {0}")]
    Write(String),
    /// Ludwig no longer keeps its files.
    #[error("Ludwig no longer has the files of tree {}", .0.short())]
    Gone(TreeId),
}

/// Files written for one errand: gone when this is dropped.
#[derive(Debug)]
pub struct Export {
    path: PathBuf,
    _dir: Option<tempfile::TempDir>,
}

impl Export {
    /// Where the files are.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// The trees of a repo's branches, and their files.
pub trait Checkouts: Send + Sync {
    /// The tree of `paths` as the tip of `branch` has them, each where it is in the repo,
    /// and nothing else; its files are kept from then on, where no session sees them. Each
    /// path must be there, and every file in them text.
    fn tree(
        &self,
        repo: &Path,
        branch: &Branch,
        paths: &[RepoPath],
    ) -> Result<TreeId, CheckoutError>;

    /// The files of `tree`, as they were kept, written out for an errand.
    fn export(&self, repo: &Path, tree: &TreeId) -> Result<Export, CheckoutError>;

    /// What changed from `from` to `to`, or what `to` has if there is no `from`.
    fn diff(&self, repo: &Path, from: Option<&TreeId>, to: &TreeId) -> Result<Diff, CheckoutError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_is_named_as_git_would() {
        for good in ["develop", "feature/infra-errands", "v1.2", "a_b"] {
            assert!(good.parse::<Branch>().is_ok(), "{good}");
        }
        for bad in [
            "", "-x", ".x", "a..b", "a//b", "a/", "/a", "a.lock", "a b", "a~1", "a^", "a:b",
            "@{-1}", "a.", "ö",
        ] {
            assert!(bad.parse::<Branch>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_repo_path_stays_in_the_repo() {
        for good in ["justfile", "infra", "infra/openstack/.state", ".github"] {
            assert!(good.parse::<RepoPath>().is_ok(), "{good}");
        }
        for bad in [
            "", "/etc", "a/../b", "..", ".", "a//b", "a/", ".git", "a/.GIT/x", "-x", "a\nb", "a\0b",
        ] {
            assert!(bad.parse::<RepoPath>().is_err(), "{bad:?}");
        }
        let infra: RepoPath = "infra".parse().unwrap();
        assert!(infra.holds(&"infra/openstack".parse().unwrap()));
        assert!(infra.holds(&infra));
        assert!(!infra.holds(&"infrastructure".parse().unwrap()));
    }

    #[test]
    fn a_tree_id_is_hex() {
        let id = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
        assert_eq!(id.parse::<TreeId>().unwrap().short(), "4b825dc642cb");
        for bad in [
            "",
            "4B825DC642CB6EB9A060E54BF8D69288FBEE4904",
            "x",
            &id[1..],
        ] {
            assert!(bad.parse::<TreeId>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_long_diff_is_cut_at_a_line() {
        let line = "+ a line of the diff\n";
        let text = line.repeat(DIFF_CAP / line.len() + 10);
        let cut = Diff::cut(&text);
        assert!(cut.truncated);
        assert!(cut.text.len() <= DIFF_CAP && cut.text.ends_with('\n'));
        assert_eq!(
            Diff::cut("+a\n"),
            Diff {
                text: "+a\n".into(),
                truncated: false
            }
        );
    }
}
