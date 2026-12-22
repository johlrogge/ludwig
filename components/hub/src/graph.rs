//! What issues wait for, across the listed repos: folded from the same looks as the decks.
//! A reference that the looks can't resolve, to a repo that isn't listed or read, or to an
//! issue that isn't there, is unknown, and never done.

use std::collections::{BTreeMap, BTreeSet};

use bus::RepoName;
use issue::{Issue, IssueNumber, Shelf, Status};
use serde::Serialize;

use crate::issues::Shelves;

/// An issue that a card waits for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Need {
    /// As `needs:` names it, or the card's own repo.
    pub repo: String,
    pub number: IssueNumber,
    /// `None` when it is unknown.
    pub title: Option<String>,
    pub state: NeedState,
}

impl Need {
    /// "ludwig #30 Secrets (open)", or "mdma #4 (unknown)".
    pub fn shown(&self) -> String {
        let Self {
            repo,
            number,
            title,
            state,
        } = self;
        let title = title.as_ref().map(|title| format!(" {title}"));
        format!("{repo} {number}{} ({state})", title.unwrap_or_default())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NeedState {
    Open,
    Doing,
    Done,
    /// Its repo isn't listed or read, or it has no such issue.
    Unknown,
}

/// An issue, not done, that waits for a card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldUp {
    pub repo: RepoName,
    pub number: IssueNumber,
    pub title: String,
}

impl std::fmt::Display for NeedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NeedState::Open => "open",
            NeedState::Doing => "doing",
            NeedState::Done => "done",
            NeedState::Unknown => "unknown",
        })
    }
}

type Key = (RepoName, IssueNumber);

/// The issues of the listed repos whose files were read, and what each waits for.
pub struct Graph<'a> {
    issues: BTreeMap<Key, &'a Issue>,
    /// What each issue's needs resolve to, `None` for unknown; in `needs:` order.
    edges: BTreeMap<Key, Vec<(Need, Option<Key>)>>,
}

impl<'a> Graph<'a> {
    /// From the latest looks.
    pub fn of(shelves: &'a Shelves) -> Self {
        let read = shelves.repos().filter_map(|repo| match shelves.of(repo) {
            Some(Some(Shelf::Read(issues))) => Some((repo, issues)),
            _ => None,
        });
        let issues: BTreeMap<Key, &Issue> = read
            .flat_map(|(repo, issues)| issues.iter().map(|i| ((repo.clone(), i.number), i)))
            .collect();
        let resolve = |from: &RepoName, need: &issue::Need| {
            let repo = need.repo.clone().unwrap_or_else(|| from.to_string());
            let found = issues
                .iter()
                .find(|((r, n), _)| r.to_string() == repo && *n == need.number);
            let (key, issue) = match found {
                Some((key, issue)) => (Some(key.clone()), Some(*issue)),
                None => (None, None),
            };
            let need = Need {
                repo,
                number: need.number,
                title: issue.map(|issue| issue.title.clone()),
                state: issue.map_or(NeedState::Unknown, |issue| match issue.status {
                    Status::Open => NeedState::Open,
                    Status::Doing => NeedState::Doing,
                    Status::Done => NeedState::Done,
                }),
            };
            (need, key)
        };
        let edges = issues
            .iter()
            .map(|((repo, number), issue)| {
                let needs = issue.needs.iter().map(|need| resolve(repo, need));
                ((repo.clone(), *number), needs.collect())
            })
            .collect();
        Self { issues, edges }
    }

    /// What it waits for, in `needs:` order.
    pub fn needs(&self, repo: &RepoName, number: IssueNumber) -> Vec<Need> {
        let edges = self
            .edges
            .get(&(repo.clone(), number))
            .into_iter()
            .flatten();
        edges.map(|(need, _)| need.clone()).collect()
    }

    /// Whether all it waits for is done.
    pub fn ready(&self, repo: &RepoName, number: IssueNumber) -> bool {
        let needs = self.needs(repo, number);
        needs.iter().all(|need| need.state == NeedState::Done)
    }

    /// The issues, not done, that wait for it: by repo name, then by number.
    pub fn holds_up(&self, repo: &RepoName, number: IssueNumber) -> Vec<HeldUp> {
        let target = (repo.clone(), number);
        let waiting = self.issues.iter().filter(|(key, issue)| {
            issue.status != Status::Done && self.targets(key).any(|to| *to == target)
        });
        let held = waiting.map(|((repo, number), issue)| HeldUp {
            repo: repo.clone(),
            number: *number,
            title: issue.title.clone(),
        });
        held.collect()
    }

    /// Whether it waits for itself, through issues that aren't done.
    pub fn in_cycle(&self, repo: &RepoName, number: IssueNumber) -> bool {
        let start = (repo.clone(), number);
        let mut seen = BTreeSet::new();
        let mut todo: Vec<&Key> = self.open_targets(&start).collect();
        while let Some(key) = todo.pop() {
            if *key == start {
                return true;
            }
            if seen.insert(key) {
                todo.extend(self.open_targets(key));
            }
        }
        false
    }

    /// What its needs resolve to.
    fn targets(&self, key: &Key) -> impl Iterator<Item = &Key> {
        let edges = self.edges.get(key).into_iter().flatten();
        edges.filter_map(|(_, to)| to.as_ref())
    }

    /// What its needs resolve to, if it isn't done: a done issue waits for nothing.
    fn open_targets(&self, key: &Key) -> impl Iterator<Item = &Key> {
        let open = self
            .issues
            .get(key)
            .is_some_and(|i| i.status != Status::Done);
        self.targets(key).filter(move |_| open)
    }
}
