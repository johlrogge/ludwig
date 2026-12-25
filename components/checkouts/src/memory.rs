//! Branches in memory, for tests: each a set of files that a test commits to.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sha2::{Digest, Sha256};

use crate::{Branch, CheckoutError, Checkouts, Diff, Export, RepoPath, TreeId};

type Files = BTreeMap<String, String>;

#[derive(Default)]
pub struct MemoryCheckouts {
    branches: Mutex<HashMap<(PathBuf, String), Files>>,
    trees: Mutex<HashMap<TreeId, Files>>,
    exported: Mutex<Vec<(PathBuf, Files)>>,
}

impl MemoryCheckouts {
    /// Commit `text` at `path` on the repo's `branch`.
    pub fn commit(&self, repo: &Path, branch: &str, path: &str, text: &str) -> &Self {
        let mut branches = self.branches.lock().unwrap_or_else(|e| e.into_inner());
        let files = branches
            .entry((repo.to_owned(), branch.to_owned()))
            .or_default();
        files.insert(path.to_owned(), text.to_owned());
        self
    }

    /// Lose the kept files of `tree`, as a daemon whose data was deleted would.
    pub fn forget(&self, tree: &TreeId) {
        self.trees
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(tree);
    }

    /// What was exported, in order, and where: what an errand would see.
    pub fn exported(&self) -> Vec<(PathBuf, BTreeMap<String, String>)> {
        self.exported
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl Checkouts for MemoryCheckouts {
    fn tree(
        &self,
        repo: &Path,
        branch: &Branch,
        paths: &[RepoPath],
    ) -> Result<TreeId, CheckoutError> {
        let branches = self.branches.lock().unwrap_or_else(|e| e.into_inner());
        let files = branches.get(&(repo.to_owned(), branch.to_string()));
        let files = files.ok_or_else(|| CheckoutError::NoBranch(branch.clone()))?;
        let under = |path: &RepoPath, file: &str| {
            file == path.as_str()
                || file
                    .strip_prefix(path.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        };
        for path in paths {
            if !files.keys().any(|file| under(path, file)) {
                let (path, branch) = (path.clone(), branch.clone());
                return Err(CheckoutError::NoPath { path, branch });
            }
        }
        let kept: Files = files
            .iter()
            .filter(|(file, _)| paths.iter().any(|path| under(path, file)))
            .map(|(file, text)| (file.clone(), text.clone()))
            .collect();
        if let Some(file) = kept.iter().find(|(_, text)| text.contains('\0')) {
            return Err(CheckoutError::Refused(format!(
                "{}: not text, so the operator couldn't read what runs",
                file.0
            )));
        }
        let mut hash = Sha256::new();
        for (file, text) in &kept {
            hash.update(format!("{}:{file}{}:{text}", file.len(), text.len()));
        }
        let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        let tree: TreeId = hex.parse().map_err(|_| CheckoutError::Git("hash".into()))?;
        let mut trees = self.trees.lock().unwrap_or_else(|e| e.into_inner());
        trees.insert(tree.clone(), kept);
        Ok(tree)
    }

    fn export(&self, _: &Path, tree: &TreeId) -> Result<Export, CheckoutError> {
        let files = self.files(tree)?;
        let mut exported = self.exported.lock().unwrap_or_else(|e| e.into_inner());
        let path = PathBuf::from(format!("/memory/exports/{}", exported.len() + 1));
        exported.push((path.clone(), files));
        Ok(Export { path, _dir: None })
    }

    /// Each file that changed, its old lines taken out and its new ones put in.
    fn diff(&self, _: &Path, from: Option<&TreeId>, to: &TreeId) -> Result<Diff, CheckoutError> {
        let old = from
            .map(|from| self.files(from))
            .transpose()?
            .unwrap_or_default();
        let new = self.files(to)?;
        let mut names: Vec<&String> = old.keys().chain(new.keys()).collect();
        names.sort();
        names.dedup();
        let mut text = String::new();
        for name in names {
            let (before, after) = (old.get(name), new.get(name));
            if before == after {
                continue;
            }
            text.push_str(&format!("--- a/{name}\n+++ b/{name}\n"));
            let lines = |file: Option<&String>, sign| {
                let file = file.map(String::as_str).unwrap_or_default();
                file.lines()
                    .map(|line| format!("{sign}{line}\n"))
                    .collect::<String>()
            };
            text.push_str(&lines(before, '-'));
            text.push_str(&lines(after, '+'));
        }
        Ok(Diff::cut(&text))
    }
}

impl MemoryCheckouts {
    fn files(&self, tree: &TreeId) -> Result<Files, CheckoutError> {
        let trees = self.trees.lock().unwrap_or_else(|e| e.into_inner());
        let files = trees.get(tree).cloned();
        files.ok_or_else(|| CheckoutError::Gone(tree.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_is_of_the_listed_paths_alone() {
        let checkouts = MemoryCheckouts::default();
        let repo = Path::new("/projects/presemble");
        checkouts
            .commit(repo, "develop", "justfile", "plan:\n")
            .commit(repo, "develop", "infra/main.tf", "a\n")
            .commit(repo, "develop", "src/lib.rs", "x\n");
        let paths: Vec<RepoPath> = ["justfile", "infra"].map(|p| p.parse().unwrap()).into();
        let develop: Branch = "develop".parse().unwrap();
        let first = checkouts.tree(repo, &develop, &paths).unwrap();
        checkouts.commit(repo, "develop", "src/lib.rs", "y\n");
        assert_eq!(checkouts.tree(repo, &develop, &paths).unwrap(), first);
        checkouts.commit(repo, "develop", "infra/main.tf", "b\n");
        let second = checkouts.tree(repo, &develop, &paths).unwrap();
        assert_ne!(second, first);
        let diff = checkouts.diff(repo, Some(&first), &second).unwrap();
        assert_eq!(
            diff.text,
            "--- a/infra/main.tf\n+++ b/infra/main.tf\n-a\n+b\n"
        );
        let export = checkouts.export(repo, &second).unwrap();
        let [(path, files)] = &checkouts.exported()[..] else {
            panic!("one export");
        };
        assert_eq!(path, export.path());
        assert_eq!(
            files.keys().collect::<Vec<_>>(),
            ["infra/main.tf", "justfile"]
        );
        let missing = checkouts.tree(repo, &develop, &["docs".parse().unwrap()]);
        assert_eq!(missing.unwrap_err().to_string(), "docs is not on develop");
    }
}
