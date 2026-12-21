//! All that the page shows: the contract is `components/page/web/src/api.ts`.

use std::fmt::Display;

use bus::view::show_time;
use bus::{Bus, RepoName};
use chrono::TimeZone;
use runner::{Run, RunId};
use serde::Serialize;

use crate::Runs;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    #[serde(flatten)]
    pub bus: bus::view::View,
    /// The repos Ludwig starts sessions for, in the operator's order.
    pub managed: Vec<Managed>,
    /// What is wrong with that list or with reading what runs.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Managed {
    pub name: RepoName,
    pub dir: String,
    pub limit: String,
    pub run: RunView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum RunView {
    Stopped,
    Running {
        id: RunId,
        since: String,
        memory: String,
        processes: usize,
        join: String,
    },
    Failed {
        at: String,
        why: String,
    },
}

impl View {
    pub(crate) fn of<Z: TimeZone>(bus: &Bus, runs: &Runs, zone: &Z) -> Self
    where
        Z::Offset: Display,
    {
        let managed = runs.managed.iter().map(|(repo, run)| Managed {
            name: repo.name.clone(),
            dir: repo.dir.display().to_string(),
            limit: repo.memory.to_string(),
            run: run_view(&repo.name, run, zone),
        });
        Self {
            bus: bus.view(zone),
            managed: managed.collect(),
            problem: runs.problem.clone(),
        }
    }
}

fn run_view<Z: TimeZone>(repo: &RepoName, run: &Run, zone: &Z) -> RunView
where
    Z::Offset: Display,
{
    match run {
        Run::Stopped => RunView::Stopped,
        Run::Running { id, since, usage } => RunView::Running {
            id: id.clone(),
            since: show_time(*since, zone),
            memory: usage.memory.rounded().to_string(),
            processes: usage.processes,
            join: format!("ludwig join {}", quoted(repo)),
        },
        Run::Failed { at, why } => RunView::Failed {
            at: show_time(*at, zone),
            why: why.to_string(),
        },
    }
}

/// The name as one word in a shell.
fn quoted(repo: &RepoName) -> String {
    let name = repo.to_string();
    let plain = |c: char| c.is_alphanumeric() || "-_.".contains(c);
    if name.chars().all(plain) && !name.starts_with('-') {
        return name;
    }
    format!("'{}'", name.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_word_in_the_command_to_join() {
        for (name, word) in [
            ("utsikt", "utsikt"),
            ("my repo", "'my repo'"),
            ("it's; ls", r"'it'\''s; ls'"),
        ] {
            assert_eq!(quoted(&name.parse().unwrap()), word);
        }
    }
}
