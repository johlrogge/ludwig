//! How much room the disks have, and what each listed repo takes of them, from the looks so
//! far. Never facts: what is on the disks is looked at again, and kept in memory.
//! Only places that the operator listed, or Ludwig's own, are looked at, never one that a
//! session names.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Display};
use std::path::PathBuf;

use bus::RepoName;
use bus::view::show_time;
use chrono::{DateTime, TimeZone, Utc};
use disk::{Bytes, Space, Tally};
use runner::{Instance, Runner};
use serde::Serialize;

/// A disk that was low is no longer once it has this much more free than the threshold, so
/// that a disk at the edge doesn't tell the coordinator again and again.
pub const MARGIN: Bytes = Bytes::gb(5);

/// What the hub watches besides the listed repos' directories.
pub struct Watched {
    /// Ludwig's data, where the sessions' homes are.
    pub data: PathBuf,
    /// The Nix store, if this computer has one.
    pub nix: Option<PathBuf>,
    /// A disk with less free than this is low.
    pub warn: Bytes,
    /// Where each repo's session home is.
    pub instance: Instance,
}

/// What is on a disk, as the page names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Repo(RepoName),
    Data,
    Nix,
}

impl Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Place::Repo(repo) => write!(f, "{repo}"),
            Place::Data => f.write_str("Ludwig's data"),
            Place::Nix => f.write_str("/nix"),
        }
    }
}

/// A repo's directories, which its sizes are measured in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    pub repo: RepoName,
    pub checkout: PathBuf,
    pub home: PathBuf,
}

/// What a repo took at a measuring that began `at`.
struct Measured {
    checkout: Tally,
    home: Tally,
    at: DateTime<Utc>,
}

impl Measured {
    fn total(&self) -> Bytes {
        Bytes(self.checkout.total.0 + self.home.total.0)
    }
}

#[derive(Default)]
pub struct Disks {
    /// `None` while nothing is watched.
    watched: Option<Watched>,
    repos: Vec<Dirs>,
    /// By device, from the last look.
    disks: BTreeMap<u64, Space>,
    /// The disks that the coordinator was told are low, until they have enough again: also
    /// while a look doesn't find them, so that a look that fails doesn't tell again.
    told: BTreeSet<u64>,
    /// Why the coordinator couldn't be told that a disk is low, until it is.
    untold: BTreeMap<u64, String>,
    /// Which disk each place was on at the last look, in the order of [`Self::places`].
    on: Vec<(Place, u64)>,
    /// What went wrong at the last look at the space.
    space_problems: Vec<String>,
    sizes: BTreeMap<RepoName, Measured>,
    size_problems: BTreeMap<RepoName, String>,
    /// Whether the last measuring of the sizes was given up.
    sizes_given_up: bool,
}

/// A disk as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiskView {
    pub mount: String,
    /// What is on it, such as "ludwig, mdma, Ludwig's data, /nix".
    pub holds: String,
    pub free: String,
    pub size: String,
    /// Whether it has less free than the threshold.
    pub low: bool,
}

impl Disks {
    /// Watch the listed repos' directories and session homes, and these.
    pub fn watching(runner: &Runner, watched: Watched) -> Self {
        let repos = runner.repos().iter().map(|repo| Dirs {
            repo: repo.name.clone(),
            checkout: repo.dir.clone(),
            home: watched.instance.places(&repo.name).home,
        });
        Self {
            repos: repos.collect(),
            watched: Some(watched),
            ..Self::default()
        }
    }

    /// Where to look at the space: each repo's directory, Ludwig's data, which has the
    /// homes, and the Nix store.
    pub fn places(&self) -> Vec<(Place, PathBuf)> {
        let Some(watched) = &self.watched else {
            return Vec::new();
        };
        let repos = self.repos.iter();
        let repos = repos.map(|dirs| (Place::Repo(dirs.repo.clone()), dirs.checkout.clone()));
        let data = (Place::Data, watched.data.clone());
        let nix = watched.nix.clone().map(|nix| (Place::Nix, nix));
        repos.chain([data]).chain(nix).collect()
    }

    /// Where to measure the sizes, one repo after another.
    pub fn dirs(&self) -> Vec<Dirs> {
        self.repos.clone()
    }

    fn warn(&self) -> Bytes {
        self.watched
            .as_ref()
            .map_or(Bytes(0), |watched| watched.warn)
    }

    /// Take in a look at the space. A low disk that has enough again, with the margin, is
    /// no longer low.
    pub fn take_space(&mut self, looks: Vec<(Place, Result<Space, String>)>) {
        let warn = self.warn();
        self.space_problems.clear();
        self.on.clear();
        let mut found = BTreeMap::new();
        for (place, space) in looks {
            match space {
                Ok(space) => {
                    self.on.push((place, space.device));
                    found.insert(space.device, space);
                }
                Err(why) => self
                    .space_problems
                    .push(format!("cannot tell how much room {place} has: {why}")),
            }
        }
        let enough = found
            .iter()
            .filter(|(_, space)| space.free.0 >= warn.0.saturating_add(MARGIN.0));
        let enough: Vec<u64> = enough.map(|(device, _)| *device).collect();
        for device in enough {
            self.told.remove(&device);
        }
        // Only a disk that is still low has a tell that is still due.
        let low = |device: &u64| found.get(device).is_some_and(|space| space.free < warn);
        self.untold.retain(|device, _| low(device));
        self.disks = found;
    }

    /// The look at the space takes too long.
    pub fn give_up_space(&mut self, why: &str) {
        let problem = format!("cannot tell how much room the disks have: {why}");
        self.space_problems = vec![problem];
    }

    /// The disks that are low, and the coordinator wasn't told of yet.
    pub fn falling(&self) -> Vec<u64> {
        let warn = self.warn();
        let disks = self.disks.iter();
        let falling =
            disks.filter(|(device, space)| space.free < warn && !self.told.contains(device));
        falling.map(|(device, _)| *device).collect()
    }

    /// Whether the coordinator was told that this disk is low, or why not. What is wrong
    /// comes back the first time, for the daemon's output; it is a problem until it is told.
    pub fn told(&mut self, device: u64, told: Result<(), String>) -> Option<String> {
        let why = match told {
            Ok(()) => {
                self.told.insert(device);
                self.untold.remove(&device);
                return None;
            }
            Err(why) => why,
        };
        let mount = self
            .disks
            .get(&device)
            .map(|space| space.mount.display().to_string());
        let mount = mount.unwrap_or_else(|| "a disk".to_owned());
        let problem = format!("cannot tell the coordinator that {mount} is low: {why}");
        let new = self.untold.get(&device) != Some(&problem);
        self.untold.insert(device, problem.clone());
        new.then_some(problem)
    }

    /// Take in what a repo takes, from a measuring that began `at`.
    pub fn take_sizes(
        &mut self,
        repo: &RepoName,
        checkout: Result<Tally, String>,
        home: Result<Tally, String>,
        at: DateTime<Utc>,
    ) {
        self.sizes_given_up = false;
        match (checkout, home) {
            (Ok(checkout), Ok(home)) => {
                self.size_problems.remove(repo);
                let measured = Measured { checkout, home, at };
                self.sizes.insert(repo.clone(), measured);
            }
            (Err(why), _) | (_, Err(why)) => {
                let why = format!("cannot measure what {repo} takes: {why}");
                self.size_problems.insert(repo.clone(), why);
            }
        }
    }

    /// The measuring takes too long.
    pub fn give_up_sizes(&mut self) {
        self.sizes_given_up = true;
    }

    fn holds(&self, device: u64) -> impl Iterator<Item = &Place> {
        let on = self.on.iter().filter(move |(_, on)| *on == device);
        on.map(|(place, _)| place)
    }

    /// "ludwig, mdma, Ludwig's data, /nix".
    fn holds_text(&self, device: u64) -> String {
        let holds = self.holds(device).map(ToString::to_string);
        holds.collect::<Vec<_>>().join(", ")
    }

    /// "/ (holds /nix) has 3.2 GB free of 118 GB, under 20 GB".
    fn named(&self, device: u64, space: &Space) -> String {
        let holds = self.holds_text(device);
        let Space {
            mount, free, size, ..
        } = space;
        let mount = mount.display();
        let warn = self.warn();
        format!("{mount} (holds {holds}) has {free} free of {size}, under {warn}")
    }

    /// What is wrong: one line per low disk, and what couldn't be looked at or measured.
    pub fn problems<Z: TimeZone>(&self, zone: &Z) -> Vec<String>
    where
        Z::Offset: Display,
    {
        let warn = self.warn();
        let low = self.disks.iter().filter(|(_, space)| space.free < warn);
        let low = low.map(|(device, space)| self.named(*device, space));
        let given_up = self.sizes_given_up.then(|| {
            let last = self.sizes.values().map(|measured| measured.at).max();
            match last {
                Some(at) => format!(
                    "what the repos take was not measured since {}: the measuring takes too long",
                    show_time(at, zone)
                ),
                None => "what the repos take was never measured: the measuring takes too long"
                    .to_owned(),
            }
        });
        low.chain(self.untold.values().cloned())
            .chain(self.space_problems.iter().cloned())
            .chain(self.size_problems.values().cloned())
            .chain(given_up)
            .collect()
    }

    /// What the coordinator is told when a disk becomes low: the repos that take most of
    /// it, so that it can ask the biggest to clean up.
    pub fn fell_text(&self, device: u64, now: DateTime<Utc>) -> Option<String> {
        let disk = self.disks.get(&device)?;
        let mut text = format!(
            "The disk {}, the operator's disk.warn in repos.json.",
            self.named(device, disk)
        );
        let mut biggest: Vec<_> = self
            .sizes
            .iter()
            .map(|(repo, measured)| (repo, measured, self.taken_on(repo, measured, device)))
            .filter(|(_, _, taken)| taken.0 > 0)
            .collect();
        biggest.sort_by_key(|(_, _, taken)| std::cmp::Reverse(*taken));
        let biggest: Vec<_> = biggest
            .iter()
            .take(3)
            .map(|(repo, measured, _)| {
                let minutes = (now - measured.at).num_minutes().max(0);
                format!(
                    "{repo} takes {}; measured {minutes} minutes ago",
                    taken(measured)
                )
            })
            .collect();
        match biggest.is_empty() {
            true => text.push_str(" No listed repo on it was measured yet."),
            false => {
                text.push_str(" The listed repos that take most of it, as last measured: ");
                text.push_str(&biggest.join("; "));
                text.push_str(
                    ". Ask the biggest to clean up what can be made again, such as builds and \
                     merged worktrees.",
                );
            }
        }
        if self.holds(device).any(|place| *place == Place::Nix) {
            text.push_str(
                " /nix is on it too: collecting its garbage is the operator's to do, not a \
                 repo's.",
            );
        }
        Some(text)
    }

    /// What a repo takes on one disk: its checkout if it is there, and its home if
    /// Ludwig's data is.
    fn taken_on(&self, repo: &RepoName, measured: &Measured, device: u64) -> Bytes {
        let on = |place: &Place| self.on.iter().any(|(at, on)| at == place && *on == device);
        let checkout = on(&Place::Repo(repo.clone())).then_some(measured.checkout.total.0);
        let home = on(&Place::Data).then_some(measured.home.total.0);
        Bytes(checkout.unwrap_or(0) + home.unwrap_or(0))
    }

    pub fn view(&self) -> Vec<DiskView> {
        let warn = self.warn();
        let disks = self.disks.iter().map(|(device, space)| DiskView {
            mount: space.mount.display().to_string(),
            holds: self.holds_text(*device),
            free: space.free.to_string(),
            size: space.size.to_string(),
            low: space.free < warn,
        });
        disks.collect()
    }

    /// What a listed repo takes of the disks, as last measured: "Takes 143 GB: checkout
    /// 85 GB (builds 80 GB), 4 worktrees 58 GB, home 3 GB; measured 21 Dec 14:05".
    pub fn of<Z: TimeZone>(&self, repo: &RepoName, zone: &Z) -> Option<String>
    where
        Z::Offset: Display,
    {
        let measured = self.sizes.get(repo)?;
        let at = show_time(measured.at, zone);
        Some(format!("Takes {}; measured {at}", taken(measured)))
    }
}

/// "143 GB: checkout 85 GB (builds 80 GB), 4 worktrees 58 GB, home 3 GB", "at least" so
/// much if something couldn't be read.
fn taken(measured: &Measured) -> String {
    let Measured { checkout, home, .. } = measured;
    let in_worktrees = checkout.in_worktrees();
    let mut parts = vec![format!(
        "checkout {}",
        Bytes(checkout.total.0 - in_worktrees.0)
    )];
    if checkout.builds.0 > 0 {
        parts[0].push_str(&format!(" (builds {})", checkout.builds));
    }
    match checkout.worktrees.len() {
        0 => {}
        1 => parts.push(format!("1 worktree {in_worktrees}")),
        count => parts.push(format!("{count} worktrees {in_worktrees}")),
    }
    parts.push(format!("home {}", home.total));
    let unreadable = checkout.unreadable + home.unreadable;
    let at_least = if unreadable > 0 { "at least " } else { "" };
    format!("{at_least}{}: {}", measured.total(), parts.join(", "))
}
