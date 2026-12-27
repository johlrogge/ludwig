//! All that the page shows: the contract is `components/page/web/src/api.ts`.

use std::fmt::Display;

use bus::RepoName;
use bus::view::show_time;
use chrono::TimeZone;
use devices::DeviceId;
use runner::{Run, RunId, TOTAL_MEMORY};
use serde::Serialize;

use crate::decks::{Deck, Sources, decks};
use crate::disks::{DiskView, Disks};
use crate::runs::Known;
use crate::sessions::Session;
use crate::{RunCard, continue_failed};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    #[serde(flatten)]
    pub bus: bus::view::View<Session>,
    /// The repos Ludwig starts sessions for, in the operator's order, and then others whose
    /// session still runs.
    pub managed: Vec<Managed>,
    /// One for each listed repo, in the operator's order, then others heard from.
    pub decks: Vec<Deck>,
    /// What is wrong with that list or with reading what runs, one thing a line.
    pub problem: Option<String>,
    /// The most memory all sessions may use together.
    pub shared_limit: String,
    /// The disks with the listed repos, Ludwig's data and the Nix store, as last looked at.
    pub disks: Vec<DiskView>,
    /// The devices that may use the page over the network, oldest first. Never their keys,
    /// nor a pairing code.
    pub devices: Vec<DeviceView>,
    /// The runs that wait for the operator's yes or no, oldest first: questions from
    /// Ludwig, for the repo whose session asked.
    pub runs: Vec<RunCard>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub id: DeviceId,
    pub name: String,
    pub paired_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Managed {
    pub name: RepoName,
    pub dir: String,
    pub limit: String,
    /// Whether the repo is on the operator's list.
    pub listed: bool,
    /// Whether the run is the last one known, because the latest look at it failed.
    pub stale: bool,
    pub run: RunView,
    /// What it takes of the disks, as last measured, ready to show; `None` before that, and
    /// for a repo that isn't listed.
    pub disk: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum RunView {
    /// It was never read.
    Unknown,
    Stopped,
    Running {
        id: RunId,
        since: String,
        memory: String,
        processes: usize,
        join: String,
        isolated: bool,
    },
    LeftBehind {
        processes: usize,
    },
    Failed {
        at: Option<String>,
        why: String,
        /// What its terminal showed last, as text; none if nothing was kept.
        last: Vec<String>,
        /// Whether it went on with the latest conversation and failed at once: then that
        /// conversation may not go on, and a new one is offered first.
        #[serde(rename = "continueFailed")]
        continue_failed: bool,
    },
}

impl View {
    pub(crate) fn of<Z: TimeZone>(sources: &Sources, zone: &Z) -> Self
    where
        Z::Offset: Display,
    {
        let Sources {
            bus,
            runs,
            activities,
            devices,
            errands,
            network,
            now,
            drafts,
            disks,
            ..
        } = sources;
        let network = network.map(str::to_owned);
        let problems: Vec<_> = runs
            .problems()
            .chain(network)
            .chain(activities.problems())
            .chain(activities.missed(bus, runs, zone, *now))
            .chain(disks.problems(zone))
            .collect();
        Self {
            bus: bus
                .view(zone, &runs.colors)
                .with_drafts(|item, part| drafts.of(item, part).map(str::to_owned))
                .with_sessions(|heard| activities.with(heard, bus, runs)),
            decks: decks(sources, zone),
            managed: runs
                .known
                .iter()
                .map(|k| managed(k, &runs.ludwig, disks, zone))
                .collect(),
            problem: (!problems.is_empty()).then(|| problems.join("\n")),
            shared_limit: TOTAL_MEMORY.to_string(),
            disks: disks.view(),
            runs: errands.cards(&runs.colors, zone, *now),
            devices: devices
                .list()
                .map(|device| DeviceView {
                    id: device.id,
                    name: device.name.to_string(),
                    paired_at: show_time(device.paired_at, zone),
                })
                .collect(),
        }
    }
}

fn managed<Z: TimeZone>(known: &Known, ludwig: &str, disks: &Disks, zone: &Z) -> Managed
where
    Z::Offset: Display,
{
    let listed = known.listed.as_ref();
    // What runs may be from before the list was changed.
    let (dir, limit) = match &known.run {
        Some(Run::Running { dir, limit, .. }) => (Some(dir), Some(limit)),
        _ => (listed.map(|r| &r.dir), listed.map(|r| &r.memory)),
    };
    let run = known.run.as_ref();
    Managed {
        name: known.name.clone(),
        dir: dir.map_or_else(String::new, |dir| dir.display().to_string()),
        limit: limit.map_or_else(String::new, ToString::to_string),
        listed: listed.is_some(),
        stale: known.stale,
        run: run.map_or(RunView::Unknown, |run| {
            run_view(&known.name, run, ludwig, zone)
        }),
        disk: listed.and_then(|_| disks.of(&known.name, zone)),
    }
}

fn run_view<Z: TimeZone>(repo: &RepoName, run: &Run, ludwig: &str, zone: &Z) -> RunView
where
    Z::Offset: Display,
{
    match run {
        Run::Stopped => RunView::Stopped,
        Run::Running {
            id,
            since,
            usage,
            isolated,
            ..
        } => RunView::Running {
            id: id.clone(),
            since: show_time(*since, zone),
            memory: usage.memory.rounded().to_string(),
            processes: usage.processes,
            join: format!("{} join {}", quoted(ludwig), quoted(&repo.to_string())),
            isolated: *isolated,
        },
        Run::LeftBehind { processes } => RunView::LeftBehind {
            processes: *processes,
        },
        Run::Failed {
            at,
            why,
            begun,
            last,
        } => RunView::Failed {
            at: at.map(|at| show_time(at, zone)),
            why: why.to_string(),
            last: last.0.clone(),
            continue_failed: continue_failed(*at, *begun),
        },
    }
}

/// A name or a path as one word in a shell.
fn quoted(name: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "-_./".contains(c);
    if name.chars().all(plain) && !name.starts_with('-') {
        return name.to_owned();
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
            (
                "/projects/ludwig/target/debug/ludwig",
                "/projects/ludwig/target/debug/ludwig",
            ),
            ("my repo", "'my repo'"),
            ("it's; ls", r"'it'\''s; ls'"),
        ] {
            assert_eq!(quoted(name), word);
        }
    }
}
