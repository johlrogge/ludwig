//! What issues wait for, across the listed repos: folded from the same looks as the decks.
//! A reference that the looks can't resolve, to a repo that isn't listed or read, or to an
//! issue that isn't there, is unknown, and never done.

use std::collections::{BTreeMap, BTreeSet, HashMap};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NeedState {
    Open,
    Doing,
    Done,
    /// Closed without being done: what waits for it waits until its `needs:` changes.
    Dropped,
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
            NeedState::Dropped => "dropped",
            NeedState::Unknown => "unknown",
        })
    }
}

type Key = (RepoName, IssueNumber);

/// The issues of the listed repos whose files were read, and what each waits for: folded
/// once, so that a card only looks things up.
pub struct Graph {
    /// Each issue's place in the vectors below.
    places: BTreeMap<Key, usize>,
    /// What each issue waits for, in `needs:` order.
    needs: Vec<Vec<Need>>,
    /// The issues, not done, that wait for each: by repo name, then by number.
    holds_up: Vec<Vec<HeldUp>>,
    /// Whether each waits for itself, through issues that aren't done.
    in_cycle: Vec<bool>,
}

impl Graph {
    /// From the latest looks.
    pub fn of(shelves: &Shelves) -> Self {
        let read = shelves.repos().filter_map(|repo| match shelves.of(repo) {
            Some(Some(Shelf::Read(issues))) => Some((repo, issues)),
            _ => None,
        });
        let issues: BTreeMap<Key, &Issue> = read
            .flat_map(|(repo, issues)| issues.iter().map(|i| ((repo.clone(), i.number), i)))
            .collect();
        let places: BTreeMap<Key, usize> = issues
            .keys()
            .enumerate()
            .map(|(place, key)| (key.clone(), place))
            .collect();
        let by_name: HashMap<(String, IssueNumber), usize> = places
            .iter()
            .map(|((repo, number), place)| ((repo.to_string(), *number), *place))
            .collect();
        let all: Vec<(&Key, &Issue)> = issues.iter().map(|(key, issue)| (key, *issue)).collect();
        let resolve = |from: &RepoName, need: &issue::Need| {
            let repo = need.repo.clone().unwrap_or_else(|| from.to_string());
            let place = by_name.get(&(repo, need.number)).copied();
            let issue = place.map(|place| all[place].1);
            let need = Need {
                repo: need.repo.clone().unwrap_or_else(|| from.to_string()),
                number: need.number,
                title: issue.map(|issue| issue.title.clone()),
                state: issue.map_or(NeedState::Unknown, |issue| match issue.status {
                    Status::Open => NeedState::Open,
                    Status::Doing => NeedState::Doing,
                    Status::Done => NeedState::Done,
                    Status::Dropped { .. } => NeedState::Dropped,
                }),
            };
            (need, place)
        };
        let resolved: Vec<Vec<(Need, Option<usize>)>> = all
            .iter()
            .map(|((repo, _), issue)| issue.needs.iter().map(|n| resolve(repo, n)).collect())
            .collect();
        // Only an issue that isn't closed waits: a done or dropped one waits for nothing.
        let waits: Vec<Vec<usize>> = all
            .iter()
            .zip(&resolved)
            .map(|((_, issue), needs)| {
                let open = !issue.status.is_closed();
                needs
                    .iter()
                    .filter_map(|(_, to)| *to)
                    .filter(|_| open)
                    .collect()
            })
            .collect();
        let mut holds_up: Vec<Vec<HeldUp>> = vec![Vec::new(); all.len()];
        for (from, targets) in waits.iter().enumerate() {
            let ((repo, number), issue) = all[from];
            let distinct: BTreeSet<usize> = targets.iter().copied().collect();
            for to in distinct {
                holds_up[to].push(HeldUp {
                    repo: repo.clone(),
                    number: *number,
                    title: issue.title.clone(),
                });
            }
        }
        let in_cycle = in_cycles(&waits);
        let needs = resolved
            .into_iter()
            .map(|needs| needs.into_iter().map(|(need, _)| need).collect())
            .collect();
        Self {
            places,
            needs,
            holds_up,
            in_cycle,
        }
    }

    fn place(&self, repo: &RepoName, number: IssueNumber) -> Option<usize> {
        self.places.get(&(repo.clone(), number)).copied()
    }

    /// What it waits for, in `needs:` order.
    pub fn needs(&self, repo: &RepoName, number: IssueNumber) -> &[Need] {
        self.place(repo, number)
            .map_or(&[], |place| self.needs[place].as_slice())
    }

    /// Whether all it waits for is done.
    pub fn ready(&self, repo: &RepoName, number: IssueNumber) -> bool {
        let needs = self.needs(repo, number);
        needs.iter().all(|need| need.state == NeedState::Done)
    }

    /// The issues, not done, that wait for it: by repo name, then by number.
    pub fn holds_up(&self, repo: &RepoName, number: IssueNumber) -> &[HeldUp] {
        self.place(repo, number)
            .map_or(&[], |place| self.holds_up[place].as_slice())
    }

    /// Whether it waits for itself, through issues that aren't done.
    pub fn in_cycle(&self, repo: &RepoName, number: IssueNumber) -> bool {
        self.place(repo, number)
            .is_some_and(|place| self.in_cycle[place])
    }
}

/// Which nodes lie on a cycle of these edges: those in a strongly connected component of
/// more than one, or with an edge to themselves. Tarjan's algorithm, with a stack of its
/// own, so that a long chain can't overflow the thread's.
fn in_cycles(edges: &[Vec<usize>]) -> Vec<bool> {
    let n = edges.len();
    let mut index: Vec<Option<usize>> = vec![None; n];
    let mut low = vec![0; n];
    let mut on_stack = vec![false; n];
    let mut stack = Vec::new();
    let mut in_cycle = vec![false; n];
    let mut next = 0;
    for root in 0..n {
        if index[root].is_some() {
            continue;
        }
        let mut calls = vec![(root, 0)];
        index[root] = Some(next);
        low[root] = next;
        next += 1;
        stack.push(root);
        on_stack[root] = true;
        while let Some((node, edge)) = calls.last_mut() {
            let node = *node;
            if let Some(&to) = edges[node].get(*edge) {
                *edge += 1;
                match index[to] {
                    None => {
                        index[to] = Some(next);
                        low[to] = next;
                        next += 1;
                        stack.push(to);
                        on_stack[to] = true;
                        calls.push((to, 0));
                    }
                    Some(at) if on_stack[to] => low[node] = low[node].min(at),
                    Some(_) => {}
                }
                continue;
            }
            calls.pop();
            if let Some((caller, _)) = calls.last() {
                low[*caller] = low[*caller].min(low[node]);
            }
            if Some(low[node]) != index[node] {
                continue;
            }
            let mut component = Vec::new();
            while let Some(member) = stack.pop() {
                on_stack[member] = false;
                component.push(member);
                if member == node {
                    break;
                }
            }
            let cycle = component.len() > 1 || edges[node].contains(&node);
            for member in component {
                in_cycle[member] = cycle;
            }
        }
    }
    in_cycle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nodes_on_a_cycle_are_found() {
        let edges = vec![vec![1], vec![2], vec![0, 3], vec![3], vec![0], vec![]];
        assert_eq!(in_cycles(&edges), [true, true, true, true, false, false]);
    }

    #[test]
    fn a_long_chain_does_not_overflow_the_stack() {
        let n = 200_000;
        let mut edges: Vec<Vec<usize>> = (0..n).map(|i| vec![i + 1]).collect();
        edges[n - 1] = vec![0];
        assert!(in_cycles(&edges).iter().all(|&cycle| cycle));
        edges[n - 1] = vec![];
        assert!(in_cycles(&edges).iter().all(|&cycle| !cycle));
    }
}
