//! Repos in memory, for tests: commits that a test makes, and refs that it puts on them.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::{Commits, Head, Oid, RefList, RefName, Refs, RefsError, Tag};

#[derive(Default)]
struct Repo {
    /// Each commit's parents.
    parents: HashMap<Oid, Vec<Oid>>,
    list: RefList,
    /// Why it can't be read, if it can't.
    fails: Option<RefsError>,
}

/// How many times something was done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Times(pub usize);

/// How often each of [`Refs`]'s methods was called.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Calls {
    pub list: Times,
    pub count: Times,
    pub tags: Times,
}

#[derive(Default)]
pub struct MemoryRefs {
    repos: Mutex<HashMap<PathBuf, Repo>>,
    commits: Mutex<Times>,
    calls: Mutex<Calls>,
}

impl MemoryRefs {
    fn with<T>(&self, repo: &Path, change: impl FnOnce(&mut Repo) -> T) -> T {
        let mut repos = self.repos.lock().unwrap_or_else(|e| e.into_inner());
        change(repos.entry(repo.to_owned()).or_default())
    }

    /// A new commit of the repo, on `parents`.
    pub fn commit(&self, repo: &Path, parents: &[&Oid]) -> Oid {
        let mut made = self.commits.lock().unwrap_or_else(|e| e.into_inner());
        made.0 += 1;
        let oid: Oid = format!("{:040x}", made.0).parse().expect("40 hex digits");
        let parents = parents.iter().map(|&parent| parent.clone()).collect();
        self.with(repo, |known| known.parents.insert(oid.clone(), parents));
        oid
    }

    /// `count` new commits of the repo, one on the other, from `on`: the last.
    pub fn commits(&self, repo: &Path, on: &Oid, count: Commits) -> Oid {
        (0..count.0).fold(on.clone(), |on, _| self.commit(repo, &[&on]))
    }

    /// The repo's branch `name` at `tip`, tracking `upstream`, a full name, if given.
    pub fn head(
        &self,
        repo: &Path,
        name: impl Into<RefName>,
        tip: &Oid,
        upstream: Option<RefName>,
    ) -> &Self {
        let head = Head {
            name: name.into(),
            tip: tip.clone(),
            upstream,
        };
        self.with(repo, |known| {
            known.list.heads.retain(|old| old.name != head.name);
            known.list.heads.push(head);
        });
        self
    }

    /// The repo no longer has its branch `name`.
    pub fn delete_head(&self, repo: &Path, name: impl Into<RefName>) -> &Self {
        let name = name.into();
        self.with(repo, |known| {
            known.list.heads.retain(|head| head.name != name)
        });
        self
    }

    /// A ref of the repo below `refs/remotes/`, such as `origin/develop`, at `oid`.
    pub fn tracking(&self, repo: &Path, name: impl Into<RefName>, oid: &Oid) -> &Self {
        let name = RefName(format!("refs/remotes/{}", name.into()));
        self.with(repo, |known| {
            known.list.tracking.retain(|(old, _)| *old != name);
            known.list.tracking.push((name, oid.clone()));
        });
        self
    }

    /// A tag of the repo, of the commit `oid`.
    pub fn tag(&self, repo: &Path, name: impl Into<RefName>, oid: &Oid) -> &Self {
        let tag = Tag {
            name: name.into(),
            commit: oid.clone(),
        };
        self.with(repo, |known| {
            known.list.tags.retain(|old| old.name != tag.name);
            known.list.tags.push(tag);
        });
        self
    }

    /// A remote that the repo's `.git/config` names, at `git@example.com:<name>.git`.
    pub fn remote(&self, repo: &Path, name: impl Into<RefName>) -> &Self {
        let name = name.into();
        let url = format!("git@example.com:{name}.git");
        self.setting(repo, format!("remote.{name}.url"), url)
    }

    /// A setting of the repo's `.git/config`, its key's section and name in lowercase;
    /// it replaces one with the same key.
    pub fn setting(
        &self,
        repo: &Path,
        key: impl Into<RefName>,
        value: impl Into<RefName>,
    ) -> &Self {
        let (key, value) = (key.into().0, value.into().0);
        self.with(repo, |known| {
            known.list.settings.retain(|(old, _)| *old != key);
            known.list.settings.push((key, value));
        });
        self
    }

    /// One more value of a setting of the repo's `.git/config`, after those it has, as a
    /// key set twice.
    pub fn more_setting(
        &self,
        repo: &Path,
        key: impl Into<RefName>,
        value: impl Into<RefName>,
    ) -> &Self {
        let (key, value) = (key.into().0, value.into().0);
        self.with(repo, |known| known.list.settings.push((key, value)));
        self
    }

    /// Something in the repo's `.git` that a push could run, such as `hooks/pre-push`.
    pub fn file(&self, repo: &Path, name: impl Into<RefName>) -> &Self {
        let name = name.into().0;
        self.with(repo, |known| known.list.files.push(name));
        self
    }

    /// The repo can't be read from now on, and why; `None` when it can again.
    pub fn fails(&self, repo: &Path, why: Option<RefsError>) -> &Self {
        self.with(repo, |known| known.fails = why);
        self
    }

    pub fn calls(&self) -> Calls {
        *self.calls.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn called(&self, which: impl FnOnce(&mut Calls) -> &mut Times) {
        let mut calls = self.calls.lock().unwrap_or_else(|e| e.into_inner());
        which(&mut calls).0 += 1;
    }

    fn read<T>(&self, repo: &Path, read: impl FnOnce(&Repo) -> T) -> Result<T, RefsError> {
        let repos = self.repos.lock().unwrap_or_else(|e| e.into_inner());
        let known = repos.get(repo);
        let known = known.ok_or_else(|| RefsError(format!("{} has no .git", repo.display())))?;
        match &known.fails {
            Some(why) => Err(why.clone()),
            None => Ok(read(known)),
        }
    }
}

impl Repo {
    /// Every commit that one of `tips` reaches, themselves too.
    fn reached(&self, tips: &[Oid]) -> BTreeSet<Oid> {
        let mut reached = BTreeSet::new();
        let mut todo: Vec<Oid> = tips.to_vec();
        while let Some(oid) = todo.pop() {
            if reached.insert(oid.clone()) {
                todo.extend(self.parents.get(&oid).into_iter().flatten().cloned());
            }
        }
        reached
    }
}

impl Refs for MemoryRefs {
    fn list(&self, repo: &Path) -> Result<RefList, RefsError> {
        self.called(|calls| &mut calls.list);
        self.read(repo, |known| known.list.clone())
    }

    fn count(
        &self,
        repo: &Path,
        tip: &Oid,
        not: &[Oid],
        cap: Commits,
    ) -> Result<Commits, RefsError> {
        self.called(|calls| &mut calls.count);
        self.read(repo, |known| {
            let not = known.reached(not);
            let ahead = known.reached(std::slice::from_ref(tip));
            Commits(ahead.difference(&not).count().min(cap.0))
        })
    }

    fn tags(&self, repo: &Path, from: &[Oid], not: &[Oid]) -> Result<Vec<RefName>, RefsError> {
        self.called(|calls| &mut calls.tags);
        self.read(repo, |known| {
            let (reached, not) = (known.reached(from), known.reached(not));
            let tags = known.list.tags.iter();
            let tags =
                tags.filter(|tag| reached.contains(&tag.commit) && !not.contains(&tag.commit));
            let mut names: Vec<RefName> = tags.map(|tag| tag.name.clone()).collect();
            names.sort();
            names
        })
    }
}
