//! What is known of the sessions that Ludwig runs, from the looks so far.

use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use bus::RepoName;
use bus::view::Colors;
use chrono::{DateTime, TimeDelta, Utc};
use repos::Repo;
use runner::{Found, Run, RunId, Runner, UnitsError};

/// A run is busy if it used more than [`BUSY`] of processor time in the last [`WINDOW`]:
/// a build, a test or a tool. Thinking uses none, so a run that isn't busy may still work.
pub const WINDOW: TimeDelta = TimeDelta::seconds(30);
pub const BUSY: Duration = Duration::from_secs(1);

/// The most samples kept of a run, whatever the clock does.
const MOST_SAMPLES: usize = 64;

pub struct Runs {
    pub known: Vec<Known>,
    /// The color of each listed repo, given out once, when the list is read.
    pub colors: Colors,
    /// What the operator runs to join a session.
    pub ludwig: String,
    /// What is wrong for as long as the daemon runs.
    lasting: Vec<String>,
    /// What is wrong with the repos' own doors.
    pub doors: Vec<String>,
    /// What went wrong at the latest look.
    latest: Vec<String>,
    /// The runs that were seen to run and then not, since the daemon started.
    ended: Vec<Ended>,
    /// The processor time of each repo's run that runs, at the good looks of the last
    /// [`WINDOW`].
    cpu: BTreeMap<RepoName, Samples>,
}

/// Processor time used by one run so far, as looks found it, oldest first.
struct Samples {
    run: RunId,
    taken: VecDeque<(DateTime<Utc>, Duration)>,
}

/// A run of a repo that ran from `since` and no longer did at the look that began `seen`,
/// or when the next one started.
struct Ended {
    repo: RepoName,
    since: DateTime<Utc>,
    seen: DateTime<Utc>,
}

/// The latest look at a repo's run failed, so what runs for it can't be told now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stale;

pub struct Known {
    pub name: RepoName,
    /// `None` if the repo isn't on the operator's list.
    pub listed: Option<Repo>,
    /// `None` if it was never read.
    pub run: Option<Run>,
    /// Whether the latest look failed, so that `run` is from an earlier one.
    pub stale: bool,
}

impl Runs {
    /// Before the first look.
    pub fn new(runner: &Runner, mut lasting: Vec<String>) -> Self {
        let known = runner.repos().iter().map(|repo| Known {
            name: repo.name.clone(),
            listed: Some(repo.clone()),
            run: None,
            stale: false,
        });
        let listed = runner.repos();
        let names: Vec<_> = listed.iter().map(|repo| repo.name.to_string()).collect();
        let wishes = names.iter().map(String::as_str);
        let wishes: Vec<_> = wishes.zip(listed.iter().map(|repo| repo.color)).collect();
        let given = palette::assign(&wishes);
        lasting.extend(given.refused.iter().map(|refused| {
            let color = refused.color;
            let (repo, holder) = (&names[refused.repo], &names[refused.holder]);
            format!("{repo} wishes for {color}; {holder} has it")
        }));
        let names = listed.iter().map(|repo| repo.name.clone());
        Self {
            known: known.collect(),
            colors: names.zip(given.colors).collect(),
            ludwig: runner.ludwig().display().to_string(),
            lasting,
            doors: Vec::new(),
            latest: Vec::new(),
            ended: Vec::new(),
            cpu: BTreeMap::new(),
        }
    }

    /// Take in a look that began `at` this time. Where it failed, the last that was known
    /// stays, and is stale. A run that ran at the last look and doesn't now has ended: it
    /// stopped, failed, or is gone with its repo from the list.
    pub fn take_in(&mut self, look: Result<Vec<Found>, UnitsError>, at: DateTime<Utc>) {
        self.latest.clear();
        let found = match look {
            Ok(found) => found,
            Err(error) => {
                self.latest.push(error.to_string());
                for known in &mut self.known {
                    known.stale = known.run.is_some();
                }
                return;
            }
        };
        let mut before = std::mem::take(&mut self.known);
        for Found { repo: name, run } in found {
            let position = before.iter().position(|known| known.name == name);
            let old = position.map(|position| before.remove(position));
            let (listed, last) = old.map_or((None, None), |old| (old.listed, old.run));
            let (run, stale) = match run {
                Ok(run) => {
                    self.ended
                        .extend(ended(&name, last.as_ref(), Some(&run), at));
                    self.sample(&name, &run, at);
                    (Some(run), false)
                }
                Err(error) => {
                    self.latest.push(format!("{name}: {error}"));
                    let stale = last.is_some();
                    (last, stale)
                }
            };
            self.known.push(Known {
                name,
                listed,
                run,
                stale,
            });
        }
        for gone in before {
            let ended = ended(&gone.name, gone.run.as_ref(), None, at);
            self.ended.extend(ended);
            self.cpu.remove(&gone.name);
        }
    }

    /// Keep what the run used by `at`, and forget what is older than [`WINDOW`] or of
    /// another run.
    fn sample(&mut self, repo: &RepoName, run: &Run, at: DateTime<Utc>) {
        let Run::Running { id, usage, .. } = run else {
            self.cpu.remove(repo);
            return;
        };
        let samples = self.cpu.entry(repo.clone()).or_insert_with(|| Samples {
            run: id.clone(),
            taken: VecDeque::new(),
        });
        if samples.run != *id {
            *samples = Samples {
                run: id.clone(),
                taken: VecDeque::new(),
            };
        }
        let taken = &mut samples.taken;
        taken.retain(|(when, _)| *when <= at && at - *when <= WINDOW);
        if taken.len() == MOST_SAMPLES {
            taken.pop_front();
        }
        taken.push_back((at, usage.cpu));
    }

    /// Whether the repo's run used more than [`BUSY`] of processor time in the [`WINDOW`]
    /// before `now`, as far as the looks in it tell.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the fold of what a repo does uses it")
    )]
    pub fn busy(&self, repo: &RepoName, now: DateTime<Utc>) -> bool {
        let Some(samples) = self.cpu.get(repo) else {
            return false;
        };
        let recent = samples
            .taken
            .iter()
            .filter(|(at, _)| *at <= now && now - *at <= WINDOW);
        let used: Vec<Duration> = recent.map(|(_, cpu)| *cpu).collect();
        let (Some(least), Some(most)) = (used.iter().min(), used.iter().max()) else {
            return false;
        };
        *most - *least > BUSY
    }

    /// Whether the run of the repo that ran `at` this time has ended: it was seen to end,
    /// or a run that started later runs now. Nothing is known of a repo that Ludwig doesn't
    /// run, nor of what ended before the daemon started.
    pub fn ended_after(&self, repo: &RepoName, at: DateTime<Utc>) -> bool {
        let newer = matches!(
            self.run_of(repo),
            Ok(Some(Run::Running { since, .. })) if *since > at
        );
        let seen = self.ended.iter().filter(|ended| ended.repo == *repo);
        newer || seen.into_iter().any(|e| e.since <= at && at < e.seen)
    }

    /// What is known to run for the repo, if anything is. What an earlier look found is no
    /// longer known, so a failed latest look is [`Stale`].
    pub fn run_of(&self, repo: &RepoName) -> Result<Option<&Run>, Stale> {
        let Some(known) = self.known.iter().find(|known| known.name == *repo) else {
            return Ok(None);
        };
        if known.stale {
            return Err(Stale);
        }
        Ok(known.run.as_ref())
    }

    pub fn problems(&self) -> impl Iterator<Item = String> {
        let now = self.doors.iter().chain(&self.latest);
        self.lasting.iter().chain(now).cloned()
    }
}

/// The run that ran before and doesn't now, if one did: another run is another start.
fn ended(
    repo: &RepoName,
    before: Option<&Run>,
    now: Option<&Run>,
    seen: DateTime<Utc>,
) -> Option<Ended> {
    let Some(Run::Running { id, since, .. }) = before else {
        return None;
    };
    let seen = match now {
        Some(Run::Running { id: still, .. }) if still == id => return None,
        // It ended before the next one started.
        Some(Run::Running { since: next, .. }) => seen.min(*next),
        _ => seen,
    };
    Some(Ended {
        repo: repo.clone(),
        since: *since,
        seen,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use repos::Bytes;
    use runner::{MemoryUnits, RunId, Usage};

    fn at(minute: u32) -> DateTime<Utc> {
        format!("2026-12-22T11:{minute:02}:00Z").parse().unwrap()
    }

    fn name(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    fn running(id: &str, since: u32) -> Run {
        using(id, since, 0)
    }

    /// A run that used this many milliseconds of processor time so far.
    fn using(id: &str, since: u32, cpu: u64) -> Run {
        Run::Running {
            id: RunId(id.into()),
            since: at(since),
            usage: Usage {
                cpu: Duration::from_millis(cpu),
                ..Usage::default()
            },
            dir: "/projects/mdma".into(),
            limit: Bytes::gb(8),
            isolated: true,
        }
    }

    fn found(run: Result<Run, UnitsError>) -> Vec<Found> {
        vec![Found {
            repo: name("mdma"),
            run,
        }]
    }

    fn runs() -> Runs {
        Runs::new(&Runner::new(vec![], MemoryUnits::new(|| at(0))), vec![])
    }

    #[test]
    fn a_run_ends_when_it_is_gone_or_another_runs() {
        let mdma = name("mdma");
        let mut runs = runs();
        runs.take_in(Ok(found(Ok(running("run-1", 1)))), at(2));
        assert!(!runs.ended_after(&mdma, at(3)));
        runs.take_in(Ok(found(Ok(running("run-2", 4)))), at(5));
        assert!(runs.ended_after(&mdma, at(3)), "run-1 ended");
        assert!(!runs.ended_after(&mdma, at(4)), "run-2 runs");

        // A failed look tells nothing.
        runs.take_in(Err(UnitsError("no systemd".into())), at(6));
        runs.take_in(Ok(found(Err(UnitsError("hidden".into())))), at(7));
        assert!(!runs.ended_after(&mdma, at(4)));

        runs.take_in(Ok(vec![]), at(8));
        assert!(runs.ended_after(&mdma, at(4)), "gone from the list");
        assert!(!runs.ended_after(&mdma, at(9)), "said after it ended");
        assert!(!runs.ended_after(&name("utsikt"), at(4)), "never run");
    }

    #[test]
    fn a_run_is_busy_while_it_used_more_than_a_second_in_the_last_half_minute() {
        let mdma = name("mdma");
        let mut runs = runs();
        let seconds = |s: i64| at(10) + TimeDelta::seconds(s);
        let look = |runs: &mut Runs, s, run| runs.take_in(Ok(found(Ok(run))), seconds(s));
        assert!(!runs.busy(&mdma, seconds(0)), "never looked at");
        look(&mut runs, 0, using("run-1", 1, 60_000));
        assert!(!runs.busy(&mdma, seconds(0)), "one look tells no use");
        look(&mut runs, 2, using("run-1", 1, 61_000));
        assert!(!runs.busy(&mdma, seconds(2)), "a second is not more");
        look(&mut runs, 4, using("run-1", 1, 61_200));
        assert!(runs.busy(&mdma, seconds(4)));
        look(&mut runs, 31, using("run-1", 1, 61_300));
        assert!(
            !runs.busy(&mdma, seconds(31)),
            "the use is from before the window"
        );
        look(&mut runs, 33, using("run-2", 32, 1_500));
        assert!(
            !runs.busy(&mdma, seconds(33)),
            "another run is another count"
        );
        look(&mut runs, 35, using("run-2", 32, 3_000));
        assert!(runs.busy(&mdma, seconds(35)));
        assert!(
            !runs.busy(&mdma, seconds(70)),
            "no look since tells nothing"
        );
        runs.take_in(Err(UnitsError("no systemd".into())), seconds(36));
        assert!(
            runs.busy(&mdma, seconds(36)),
            "a failed look forgets nothing"
        );
        runs.take_in(Ok(found(Ok(Run::Stopped))), seconds(37));
        assert!(!runs.busy(&mdma, seconds(37)));
    }

    #[test]
    fn a_wish_for_a_color_that_another_has_is_a_lasting_problem() {
        use palette::Color::{Red, Teal};
        let repo = |of: &str, color| repos::Repo {
            name: name(of),
            dir: format!("/projects/{of}").into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color,
            commands: Default::default(),
        };
        let repos = vec![
            repo("ludwig", Some(Teal)),
            repo("utsikt", Some(Teal)),
            repo("mdma", Some(Red)),
        ];
        let mut runs = Runs::new(&Runner::new(repos, MemoryUnits::new(|| at(0))), vec![]);
        let wished = ["utsikt wishes for teal; ludwig has it"];
        assert_eq!(runs.problems().collect::<Vec<_>>(), wished);
        runs.take_in(Ok(vec![]), at(1));
        assert_eq!(runs.problems().collect::<Vec<_>>(), wished, "it lasts");
        assert_eq!(runs.colors[&name("ludwig")], Teal);
        assert_eq!(runs.colors[&name("mdma")], Red);
        assert!(![Teal, Red].contains(&runs.colors[&name("utsikt")]));
    }
}
