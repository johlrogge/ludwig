//! A repo's refs, read by git in its box (see [`checkouts::GitBox`]): from what its `.git`
//! has, never fetched, and never with a remote asked.

use std::path::Path;

use checkouts::{GitBox, OpenGit};

use crate::{Commits, Head, Oid, RefList, RefName, Refs, RefsError, Tag};

/// What git is asked to list: each ref, its object and that object's kind, what a tag is
/// of and its kind, and the upstream of a branch.
const FORMAT: &str = "--format=%(refname)%00%(objectname)%00%(objecttype)%00%(*objectname)%00%(*objecttype)%00%(upstream)";

/// Settings of `.git/config` that a push obeys, by section and name: those that run a
/// program, or send the push elsewhere. A `*` is a name of its own, such as a remote's.
const OBEYED: [&str; 9] = [
    "core.sshcommand",
    "core.hookspath",
    "core.askpass",
    "credential.helper",
    "remote.*.pushurl",
    "remote.*.receivepack",
    "remote.*.vcs",
    "url.*.insteadof",
    "url.*.pushinsteadof",
];

/// Files in `.git` that a push runs.
const HOOKS: [&str; 1] = ["hooks/pre-push"];

pub struct GitRefs {
    boxes: GitBox,
}

impl GitRefs {
    pub fn new(boxes: GitBox) -> Self {
        Self { boxes }
    }

    fn ask(&self, git: &OpenGit, args: &[&str]) -> Result<Vec<RefName>, RefsError> {
        let printed = git.ask(args, &[])?;
        let printed = String::from_utf8(printed)
            .map_err(|_| RefsError("git listed a name that isn't UTF-8".into()))?;
        Ok(printed.lines().map(RefName::from).collect())
    }
}

/// The setting, if its key is of the pattern: where the pattern has a `*`, the key has a
/// name of its own, such as a remote's.
fn fits(key: &RefName, pattern: &RefName) -> Option<RefName> {
    let (key_text, pattern) = (&*key.0, &*pattern.0);
    let fits = match pattern.split_once('*') {
        Some((before, after)) => {
            key_text.len() > before.len() + after.len()
                && key_text.starts_with(before)
                && key_text.ends_with(after)
        }
        None => key_text == pattern,
    };
    fits.then(|| key.clone())
}

impl Refs for GitRefs {
    fn list(&self, repo: &Path) -> Result<RefList, RefsError> {
        let git = self.boxes.read(repo)?;
        let args = [
            "for-each-ref",
            FORMAT,
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ];
        let mut list = RefList::default();
        for line in self.ask(&git, &args)? {
            let fields: Vec<&str> = line.0.split('\0').collect();
            let [name, object, kind, peeled, peeled_kind, upstream] = fields[..] else {
                return Err(RefsError(format!("git listed {line:?}, not a ref")));
            };
            if let Some(name) = name.strip_prefix("refs/heads/") {
                list.heads.push(Head {
                    name: name.into(),
                    tip: object.parse()?,
                    upstream: (!upstream.is_empty()).then(|| upstream.into()),
                });
            } else if name.starts_with("refs/remotes/") {
                list.tracking.push((name.into(), object.parse()?));
            } else if let Some(name) = name.strip_prefix("refs/tags/") {
                let commit = match (kind, peeled_kind) {
                    ("commit", _) => Some(object),
                    (_, "commit") => Some(peeled),
                    _ => None,
                };
                if let Some(commit) = commit {
                    let (name, commit) = (name.into(), commit.parse()?);
                    list.tags.push(Tag { name, commit });
                }
            }
        }
        let settings = git.settings().iter();
        let keys: Vec<RefName> = settings.map(|(key, _)| key.as_str().into()).collect();
        for key in &keys {
            let remote = key.0.strip_prefix("remote.");
            let remote = remote.and_then(|rest| rest.strip_suffix(".url"));
            if let Some(remote) = remote
                && !list.remotes.iter().any(|known| known.0 == remote)
            {
                list.remotes.push(remote.into());
            }
        }
        let patterns = OBEYED.map(RefName::from);
        let set = keys.iter().filter_map(|key| {
            let fits = patterns.iter().find_map(|pattern| fits(key, pattern));
            fits.map(|key| format!("{key} in .git/config"))
        });
        let hooks = git
            .present(&HOOKS)
            .into_iter()
            .map(|hook| format!(".git/{hook}"));
        for obeyed in hooks.chain(set) {
            if !list.obeyed.contains(&obeyed) {
                list.obeyed.push(obeyed);
            }
        }
        Ok(list)
    }

    fn count(
        &self,
        repo: &Path,
        tip: &Oid,
        not: &[Oid],
        cap: Commits,
    ) -> Result<Commits, RefsError> {
        let git = self.boxes.read(repo)?;
        let most = format!("--max-count={}", cap.0);
        let mut args = vec!["rev-list", "--count", &most, tip.as_ref(), "--not"];
        args.extend(not.iter().map(AsRef::as_ref));
        let printed = self.ask(&git, &args)?;
        let counted = printed.first().and_then(|line| line.0.trim().parse().ok());
        let counted = counted.ok_or_else(|| RefsError("git rev-list gave no count".into()))?;
        Ok(Commits(counted))
    }

    fn tags(&self, repo: &Path, from: &[Oid], not: &[Oid]) -> Result<Vec<RefName>, RefsError> {
        if from.is_empty() {
            return Ok(Vec::new());
        }
        let git = self.boxes.read(repo)?;
        let merged = from.iter().map(|oid| format!("--merged={}", oid.as_ref()));
        let unmerged = not
            .iter()
            .map(|oid| format!("--no-merged={}", oid.as_ref()));
        let filters: Vec<String> = merged.chain(unmerged).collect();
        let mut args = vec!["for-each-ref", "--format=%(refname:strip=2)"];
        args.extend(filters.iter().map(String::as_str));
        args.push("refs/tags");
        self.ask(&git, &args)
    }
}

#[cfg(test)]
mod tests;
