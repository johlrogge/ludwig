//! What a repo has that its remote doesn't: the commits of its git flow branches and the
//! tags that its remote-tracking refs don't reach, as its own `.git` has them. Nothing is
//! fetched and no remote is asked: what the repo last heard of its remote is what counts,
//! and a push of Ludwig's own command brings it up to date.
//!
//! The policy is the same code for real git and for git in memory: [`look`] asks
//! [`Refs`], which only lists and walks.

mod git;
mod memory;

use std::fmt;
use std::path::Path;
use std::str::FromStr;

use checkouts::Branch;

pub use git::GitRefs;
pub use memory::{Calls, MemoryRefs, Times};

/// The most commits that are counted on a branch: more is shown as "or more".
pub const CAP: Commits = Commits(1000);

/// The name of a ref as git gave it, not yet checked: `develop`, `refs/remotes/origin/main`.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RefName(String);

impl From<&str> for RefName {
    fn from(name: &str) -> Self {
        Self(name.to_owned())
    }
}

impl From<String> for RefName {
    fn from(name: String) -> Self {
        Self(name)
    }
}

impl AsRef<str> for RefName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RefName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The id of a commit.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Oid(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is no object id: 40 or 64 lowercase hex digits")]
pub struct BadOid(String);

impl FromStr for Oid {
    type Err = BadOid;

    fn from_str(id: &str) -> Result<Self, BadOid> {
        let hex = id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        match hex && (id.len() == 40 || id.len() == 64) {
            true => Ok(Self(id.to_owned())),
            false => Err(BadOid(id.to_owned())),
        }
    }
}

impl AsRef<str> for Oid {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// A number of commits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Commits(pub usize);

/// A local branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    /// Its name below `refs/heads/`.
    pub name: RefName,
    pub tip: Oid,
    /// The full name of its upstream's remote-tracking ref, if it has one.
    pub upstream: Option<RefName>,
}

/// A tag, peeled to the commit it is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    /// Its name below `refs/tags/`.
    pub name: RefName,
    pub commit: Oid,
}

/// All that a look needs of a repo's refs, from one snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RefList {
    pub heads: Vec<Head>,
    /// Every ref below `refs/remotes/`, by its full name.
    pub tracking: Vec<(RefName, Oid)>,
    /// The tags of commits; a tag of anything else is left out.
    pub tags: Vec<Tag>,
    /// The settings of `.git/config`: each key, its section and name in lowercase, and its
    /// value. The remotes are those with a `remote.<name>.url`.
    pub settings: Vec<(String, String)>,
    /// What `.git` has beside git's own that a push could run, by its name in `.git`: a
    /// hook that isn't one of git's samples, `modules`.
    pub files: Vec<String>,
}

/// The settings that a push to the remote's url doesn't obey, or that only git's own
/// commands write; any other is warned of. A `*` is a name of its own.
const HARMLESS: [&str; 13] = [
    // What git init and git clone write: the repo's format, and how the working tree and
    // the ref logs are kept. None runs a program or changes where a push goes.
    "core.repositoryformatversion",
    "core.filemode",
    "core.bare",
    "core.logallrefupdates",
    "core.ignorecase",
    "core.precomposeunicode",
    // Where a remote is, which is shown and checked for the remote pushed to, and what a
    // fetch takes from it, which a push never reads.
    "remote.*.url",
    "remote.*.fetch",
    // A branch's upstream: a push of named branches to a named remote reads neither.
    "branch.*.remote",
    "branch.*.merge",
    "branch.*.rebase",
    // git-flow's own names, which git never reads.
    "gitflow.*",
    // Who commits: a push makes no commit.
    "user.*",
];

/// Why a repo's refs can't be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RefsError(pub String);

impl From<checkouts::CheckoutError> for RefsError {
    fn from(e: checkouts::CheckoutError) -> Self {
        Self(e.to_string())
    }
}

impl From<BadOid> for RefsError {
    fn from(e: BadOid) -> Self {
        Self(e.to_string())
    }
}

/// A repo's refs, and walks through its commits.
pub trait Refs: Send + Sync {
    /// Its heads, remote-tracking refs and tags, its settings, and what stands out in its
    /// `.git`.
    fn list(&self, repo: &Path) -> Result<RefList, RefsError>;

    /// How many commits `tip` reaches that none of `not` does, at most `cap`.
    fn count(
        &self,
        repo: &Path,
        tip: &Oid,
        not: &[Oid],
        cap: Commits,
    ) -> Result<Commits, RefsError>;

    /// The tags whose commit one of `from` reaches and none of `not` does.
    fn tags(&self, repo: &Path, from: &[Oid], not: &[Oid]) -> Result<Vec<RefName>, RefsError>;
}

impl<T: Refs + ?Sized> Refs for std::sync::Arc<T> {
    fn list(&self, repo: &Path) -> Result<RefList, RefsError> {
        (**self).list(repo)
    }

    fn count(
        &self,
        repo: &Path,
        tip: &Oid,
        not: &[Oid],
        cap: Commits,
    ) -> Result<Commits, RefsError> {
        (**self).count(repo, tip, not, cap)
    }

    fn tags(&self, repo: &Path, from: &[Oid], not: &[Oid]) -> Result<Vec<RefName>, RefsError> {
        (**self).tags(repo, from, not)
    }
}

/// How far a branch is ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Exact(Commits),
    /// The count stopped there.
    AtLeast(Commits),
}

/// Whether the remote has the branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnRemote {
    Known,
    /// It doesn't: what none of its refs reaches is counted.
    New,
}

/// A branch with commits that its remote doesn't have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ahead {
    pub branch: Branch,
    pub by: By,
    pub remote: OnRemote,
}

/// What a repo has to push, at one look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unpushed {
    /// It has no remote to push to.
    NoRemote,
    /// It has no ref of its remote: it never fetched from it nor pushed to it.
    NeverPushed { remote: Branch },
    Read {
        remote: Branch,
        branches: Vec<Ahead>,
        tags: Vec<Branch>,
        /// Branches and tags whose names Ludwig never puts in a command.
        refused: Vec<RefName>,
    },
}

/// A line to show, ready made.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(transparent)]
pub struct Line(String);

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<Line> for String {
    fn from(line: Line) -> Self {
        line.0
    }
}

/// What waits for the operator: a push of more than develop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// "To push to origin: master +1, tag 0.69.1".
    pub text: Line,
    /// `git -C <dir> push origin master 0.69.1`, for him to run.
    pub command: Line,
    /// Where the push goes: the remote's url, without a password.
    pub url: Line,
    /// What `.git` sets that the push obeys, if anything.
    pub warning: Option<Line>,
}

/// One look at a repo: what it has to push, and the refs it was worked out from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    list: RefList,
    pub unpushed: Unpushed,
}

/// Look at what the repo has to push. With the same refs as `last`, that is what it had,
/// and git walks no commits.
pub fn look(refs: &dyn Refs, repo: &Path, last: Option<&Seen>) -> Result<Seen, RefsError> {
    let list = refs.list(repo)?;
    if let Some(last) = last.filter(|last| last.list == list) {
        return Ok(last.clone());
    }
    let unpushed = unpushed(refs, repo, &list)?;
    Ok(Seen { list, unpushed })
}

/// The branches of git flow, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Flow {
    Develop,
    Main,
    Master,
    Release,
    Hotfix,
}

impl Flow {
    fn of(name: &RefName) -> Option<Self> {
        match &*name.0 {
            "develop" => Some(Self::Develop),
            "main" => Some(Self::Main),
            "master" => Some(Self::Master),
            name if name.starts_with("release/") => Some(Self::Release),
            name if name.starts_with("hotfix/") => Some(Self::Hotfix),
            _ => None,
        }
    }
}

/// The url of each remote, by its name.
fn remotes(list: &RefList) -> Vec<(RefName, RefName)> {
    let urls = list.settings.iter().filter_map(|(key, url)| {
        let name = key.strip_prefix("remote.")?.strip_suffix(".url")?;
        Some((RefName::from(name), RefName::from(url.as_str())))
    });
    let mut remotes: Vec<(RefName, RefName)> = Vec::new();
    for (name, url) in urls {
        // As git, the last one counts.
        remotes.retain(|(known, _)| *known != name);
        remotes.push((name, url));
    }
    remotes
}

fn remote_of(list: &RefList) -> Result<Option<Branch>, RefsError> {
    let remotes = remotes(list);
    let remotes: Vec<&RefName> = remotes.iter().map(|(name, _)| name).collect();
    let origin = remotes.iter().copied().find(|remote| remote.0 == "origin");
    let only = match &remotes[..] {
        [only] => Some(*only),
        _ => None,
    };
    let Some(remote) = origin.or(only) else {
        return Ok(None);
    };
    let named = remote.0.parse::<Branch>();
    named
        .map(Some)
        .map_err(|e| RefsError(format!("its remote: {e}")))
}

fn unpushed(refs: &dyn Refs, repo: &Path, list: &RefList) -> Result<Unpushed, RefsError> {
    let Some(remote) = remote_of(list)? else {
        return Ok(Unpushed::NoRemote);
    };
    let prefix = format!("refs/remotes/{remote}/");
    let tracking = list.tracking.iter();
    let tracking: Vec<_> = tracking
        .filter(|(name, _)| name.0.starts_with(&prefix))
        .collect();
    if tracking.is_empty() {
        return Ok(Unpushed::NeverPushed { remote });
    }
    let on_remote = |name: &str| {
        let found = tracking.iter().find(|(tracked, _)| tracked.0 == name);
        found.map(|(_, oid)| oid.clone())
    };
    let every: Vec<Oid> = tracking.iter().map(|(_, oid)| oid.clone()).collect();
    let mut heads: Vec<_> = list
        .heads
        .iter()
        .filter_map(|head| Flow::of(&head.name).map(|flow| (flow, head)))
        .collect();
    heads.sort_by(|(a, x), (b, y)| (a, &x.name).cmp(&(b, &y.name)));
    let (mut branches, mut refused) = (Vec::new(), Vec::new());
    for (_, head) in &heads {
        let Ok(branch) = head.name.0.parse::<Branch>() else {
            refused.push(head.name.clone());
            continue;
        };
        let upstream = head.upstream.as_ref();
        let upstream = upstream.filter(|upstream| upstream.0.starts_with(&prefix));
        let upstream = upstream.and_then(|upstream| on_remote(&upstream.0));
        let upstream = upstream.or_else(|| on_remote(&format!("{prefix}{branch}")));
        let (not, remote) = match upstream {
            Some(oid) => (vec![oid], OnRemote::Known),
            None => (every.clone(), OnRemote::New),
        };
        let counted = refs.count(repo, &head.tip, &not, CAP)?;
        let by = match counted {
            Commits(0) => continue,
            counted if counted >= CAP => By::AtLeast(CAP),
            counted => By::Exact(counted),
        };
        branches.push(Ahead { branch, by, remote });
    }
    let tips: Vec<Oid> = heads.iter().map(|(_, head)| head.tip.clone()).collect();
    let found = match tips.is_empty() {
        true => Vec::new(),
        false => refs.tags(repo, &tips, &every)?,
    };
    let mut tags = Vec::new();
    for tag in found {
        match tag.0.parse::<Branch>() {
            Ok(tag) => tags.push(tag),
            Err(_) => refused.push(tag),
        }
    }
    Ok(Unpushed::Read {
        remote,
        branches,
        tags,
        refused,
    })
}

impl Ahead {
    /// "develop +3", "release/0.70 +1000 or more, new".
    fn text(&self) -> Line {
        let by = match self.by {
            By::Exact(Commits(n)) => format!("+{n}"),
            By::AtLeast(Commits(n)) => format!("+{n} or more"),
        };
        let new = match self.remote {
            OnRemote::Known => "",
            OnRemote::New => ", new",
        };
        Line(format!("{} {by}{new}", self.branch))
    }
}

impl Seen {
    /// What the repo's deck says: "to push: develop +3, master +1, tag 0.69.1", "never
    /// pushed to origin"; nothing if all is pushed.
    pub fn deck(&self) -> Option<Line> {
        match &self.unpushed {
            Unpushed::NoRemote => Some(Line("no remote to push to".into())),
            Unpushed::NeverPushed { remote } => Some(Line(format!("never pushed to {remote}"))),
            Unpushed::Read { branches, tags, .. } => {
                let parts = parts(branches.iter(), tags);
                (!parts.is_empty()).then(|| Line(format!("to push: {}", parts.join(", "))))
            }
        }
    }

    /// What waits for the operator, if the repo has more than develop to push: its
    /// master, main, release or hotfix branches and its tags, with the command that
    /// pushes them from `dir`.
    pub fn item(&self, dir: &Path) -> Option<Item> {
        let Unpushed::Read {
            remote,
            branches,
            tags,
            ..
        } = &self.unpushed
        else {
            return None;
        };
        // develop alone is the day's work, and only on the deck.
        let waiting = branches
            .iter()
            .filter(|ahead| ahead.branch.to_string() != "develop");
        let waiting: Vec<&Ahead> = waiting.collect();
        if waiting.is_empty() && tags.is_empty() {
            return None;
        }
        let parts = parts(waiting.iter().copied(), tags);
        let names = waiting.iter().map(|ahead| ahead.branch.to_string());
        let names = names.chain(tags.iter().map(ToString::to_string));
        let dir = program::quoted(&dir.display().to_string());
        let command = format!(
            "git -C {dir} push {remote} {}",
            names.collect::<Vec<_>>().join(" ")
        );
        let url = remotes(&self.list)
            .into_iter()
            .find(|(name, _)| name.0 == remote.to_string());
        let url = url.map(|(_, url)| url).unwrap_or_default();
        Some(Item {
            text: Line(format!("To push to {remote}: {}", parts.join(", "))),
            command: Line(command),
            url: shown_url(&url),
            warning: self.warning(remote, &url),
        })
    }

    /// What stands out in `.git` that the push obeys, and a session can write: "Before you
    /// push, look at what a session could have set that the push obeys: .git/hooks/pre-push,
    /// core.sshcommand in .git/config."
    fn warning(&self, remote: &Branch, url: &RefName) -> Option<Line> {
        let files = self.list.files.iter().map(|file| format!(".git/{file}"));
        let harmless = |key: &str| {
            HARMLESS
                .iter()
                .any(|pattern| match pattern.split_once('*') {
                    Some((before, after)) => {
                        key.len() > before.len() + after.len()
                            && key.starts_with(before)
                            && key.ends_with(after)
                    }
                    None => key == *pattern,
                })
        };
        let mut keys: Vec<String> = Vec::new();
        for (key, _) in self.list.settings.iter().filter(|(key, _)| !harmless(key)) {
            let key = format!("{key} in .git/config");
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        let url = plain_url(url).is_none().then(|| {
            format!(
                "{remote}'s url {}, which is neither ssh nor https",
                shown_url(url)
            )
        });
        let found: Vec<String> = files.chain(keys).chain(url).collect();
        (!found.is_empty()).then(|| {
            Line(format!(
                "Before you push, look at what a session could have set that the push obeys: \
                 {}.",
                found.join(", ")
            ))
        })
    }

    /// The names that Ludwig never puts in a command, so it can't tell whether they are
    /// pushed.
    pub fn refused(&self) -> &[RefName] {
        match &self.unpushed {
            Unpushed::Read { refused, .. } => refused,
            _ => &[],
        }
    }

    /// What the remote has now that it didn't at `before`: "Pushed to origin: develop,
    /// master, tag 0.69.1." Only of branches and tags that the repo still has, to the same
    /// remote.
    pub fn pushed_since(&self, before: &Seen) -> Option<Line> {
        let (
            Unpushed::Read {
                remote,
                branches,
                tags,
                ..
            },
            Unpushed::Read {
                remote: then,
                branches: had,
                tags: had_tags,
                ..
            },
        ) = (&self.unpushed, &before.unpushed)
        else {
            return None;
        };
        if remote != then {
            return None;
        }
        let has_head = |branch: &Branch| {
            let name = branch.to_string();
            self.list.heads.iter().any(|head| head.name.0 == name)
        };
        let has_tag = |tag: &Branch| {
            let name = tag.to_string();
            self.list.tags.iter().any(|known| known.name.0 == name)
        };
        let pushed = had.iter().map(|ahead| &ahead.branch);
        let pushed = pushed.filter(|branch| !branches.iter().any(|now| now.branch == **branch));
        let pushed = pushed
            .filter(|branch| has_head(branch))
            .map(ToString::to_string);
        let pushed_tags = had_tags
            .iter()
            .filter(|tag| !tags.contains(tag) && has_tag(tag));
        let pushed_tags = pushed_tags.map(|tag| format!("tag {tag}"));
        let all: Vec<String> = pushed.chain(pushed_tags).collect();
        (!all.is_empty()).then(|| Line(format!("Pushed to {remote}: {}.", all.join(", "))))
    }
}

/// Whether a remote's url is one that a push goes out to by ssh or https, and no other
/// way: `user@host:path`, `ssh://…` or `https://…`, never a local path, which runs that
/// repo's hooks as the operator, nor another transport.
fn plain_url(url: &RefName) -> Option<()> {
    let url = &*url.0;
    let fine = |c: char| !c.is_whitespace() && !c.is_control();
    let scp = url.split_once(':').is_some_and(|(at, _)| {
        at.split_once('@').is_some_and(|(user, host)| {
            let user_fine = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
            let host_fine = |c: char| c.is_ascii_alphanumeric() || ".-".contains(c);
            !user.is_empty()
                && !host.is_empty()
                && !host.starts_with('-')
                && user.chars().all(user_fine)
                && host.chars().all(host_fine)
        })
    });
    let scheme = ["ssh://", "https://"].iter().any(|scheme| {
        url.strip_prefix(scheme)
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('-'))
    });
    (url.chars().all(fine) && (scp || scheme)).then_some(())
}

/// A url as the page shows it: without what an https url holds before its host, which
/// may be a password.
fn shown_url(url: &RefName) -> Line {
    let url = &*url.0;
    if let Some(rest) = url.strip_prefix("https://") {
        let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
        if let Some((_, host)) = authority.rsplit_once('@') {
            let slash = if rest.contains('/') { "/" } else { "" };
            return Line(format!("https://…@{host}{slash}{path}"));
        }
    }
    Line(url.to_owned())
}

fn parts<'a>(branches: impl Iterator<Item = &'a Ahead>, tags: &[Branch]) -> Vec<String> {
    let branches = branches.map(|ahead| ahead.text().0);
    branches
        .chain(tags.iter().map(|tag| format!("tag {tag}")))
        .collect()
}

#[cfg(test)]
mod tests;
