//! The free space on the disks, and what the repos take of it: in memory, with a clock that
//! the tests move.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use super::*;
use disk::{Bytes, MemoryDisks, Space, Tally};
use fact_log::MemoryLog;
use file_store::MemoryStorage;
use issue::MemoryFiles;
use repos::Repo;
use runner::{Instance, MemoryUnits};

const GB: u64 = 1 << 30;

fn name(name: &str) -> RepoName {
    name.parse().unwrap()
}

/// Stores facts unless the test says that it is full.
#[derive(Clone, Default)]
struct FillingLog {
    log: MemoryLog,
    full: Arc<AtomicBool>,
}

impl Log for FillingLog {
    fn read(&self) -> Result<Vec<Fact>, LogError> {
        self.log.read()
    }

    fn append(&mut self, facts: &[Fact]) -> Result<(), LogError> {
        if self.full.load(Ordering::SeqCst) {
            return Err(LogError::Broken);
        }
        self.log.append(facts)
    }
}

/// A hub that lists ludwig and mdma, in /projects on the home disk, which has Ludwig's data
/// too; /nix is on the root disk.
struct Watching {
    hub: Hub,
    disks: MemoryDisks,
    log: FillingLog,
    clock: Arc<Mutex<DateTime<Utc>>>,
}

fn home_disk(free_gb: u64) -> Space {
    Space {
        device: 1,
        mount: "/home".into(),
        free: Bytes(free_gb * GB),
        size: Bytes::gb(324),
    }
}

fn root_disk(free_gb: u64) -> Space {
    Space {
        device: 2,
        mount: "/".into(),
        free: Bytes(free_gb * GB),
        size: Bytes::gb(118),
    }
}

fn tally(total_gb: u64, builds_gb: u64, worktrees: &[u64]) -> Tally {
    let worktrees = worktrees.iter().enumerate();
    let worktrees = worktrees.map(|(n, gb)| (format!("/w/{n}").into(), Bytes::gb(*gb)));
    Tally {
        total: Bytes::gb(total_gb),
        builds: Bytes::gb(builds_gb),
        worktrees: worktrees.collect(),
        unreadable: 0,
    }
}

impl Watching {
    /// With `disks` as what the hub looks at, and `memory` as how the test changes them.
    fn open(disks: impl disk::Disks + 'static, memory: MemoryDisks) -> Self {
        let clock = Arc::new(Mutex::new("2026-12-22T14:00:00Z".parse().unwrap()));
        let read = clock.clone();
        let now = move || *read.lock().unwrap();
        let repo = |of: &str| Repo {
            name: name(of),
            dir: format!("/projects/{of}").into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color: None,
            commands: Default::default(),
        };
        let units = MemoryUnits::new(now.clone());
        let runner = Runner::new(vec![repo("ludwig"), repo("mdma")], units);
        let log = FillingLog::default();
        let data = PathBuf::from("/data/ludwig");
        let watched = Watched {
            instance: Instance::new(&data, Path::new("/run/user/1000")),
            data,
            nix: Some("/nix".into()),
            warn: Bytes::gb(20),
        };
        let hub = Hub::open(
            log.clone(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            runner,
            watching_no_sessions(),
            crate::Files::memory(MemoryFiles::default()),
            crate::Stores::in_memory(),
            vec![],
        )
        .unwrap()
        .with_disks(disks, watched);
        Self {
            hub,
            disks: memory,
            log,
            clock,
        }
    }

    fn view(&self) -> Arc<View> {
        self.hub.subscribe().unwrap().borrow().clone()
    }

    fn problems(&self) -> Vec<String> {
        let problem = self.view().problem.clone().unwrap_or_default();
        problem.lines().map(str::to_owned).collect()
    }

    /// What Ludwig itself told the coordinator, oldest first.
    fn told(&self) -> Vec<String> {
        let view = self.view();
        let messages = view.bus.messages.iter().rev();
        let messages = messages.filter(|m| m.ludwig && m.to == name("ludwig"));
        messages.map(|m| m.text.clone()).collect()
    }

    fn tick(&self, minutes: i64) {
        *self.clock.lock().unwrap() += TimeDelta::minutes(minutes);
    }
}

fn watching_no_sessions() -> Watch {
    Watch::new(::sessions::MemorySessions::default(), |_| Ok(None))
}

/// Every place has plenty of room.
fn watching() -> Watching {
    let disks = MemoryDisks::default();
    for (path, space) in [
        ("/projects/ludwig", home_disk(100)),
        ("/projects/mdma", home_disk(100)),
        ("/data/ludwig", home_disk(100)),
        ("/nix", root_disk(50)),
    ] {
        disks.has(path, Ok(space));
    }
    Watching::open(disks.clone(), disks)
}

#[test]
fn the_disks_are_shown_with_what_they_hold() {
    let w = watching();
    w.hub.look_at_space();
    let view = w.view();
    let shown: Vec<_> = view
        .disks
        .iter()
        .map(|d| (&*d.mount, &*d.holds, &*d.free, &*d.size, d.low))
        .collect();
    assert_eq!(
        shown,
        [
            (
                "/home",
                "ludwig, mdma, Ludwig's data",
                "100 GB",
                "324 GB",
                false
            ),
            ("/", "/nix", "50 GB", "118 GB", false),
        ]
    );
    assert_eq!(view.problem, None);
    assert_eq!(w.told(), Vec::<String>::new());
}

#[test]
fn a_disk_that_falls_under_the_threshold_is_a_problem_and_told_once() {
    let w = watching();
    w.hub.look_at_space();
    w.disks.has("/nix", Ok(root_disk(3)));
    w.hub.look_at_space();
    let low = "/ (holds /nix) has 3 GB free of 118 GB, under 20 GB";
    assert_eq!(w.problems(), [low]);
    assert!(w.view().disks[1].low);
    let told = w.told();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains(low), "{}", told[0]);
    assert!(told[0].contains("/nix is on it too"), "{}", told[0]);
    let warned = "under 20 GB, the operator's disk.warn in repos.json.";
    assert!(told[0].contains(warned), "{}", told[0]);
    // Still low: no second message.
    w.disks.has("/nix", Ok(root_disk(2)));
    w.hub.look_at_space();
    w.hub.look_at_space();
    assert_eq!(w.told().len(), 1);
}

#[test]
fn a_disk_is_told_again_only_after_it_rose_past_the_margin() {
    let w = watching();
    w.disks.has("/nix", Ok(root_disk(19)));
    w.hub.look_at_space();
    assert_eq!(w.told().len(), 1);
    // Over the threshold, but not past the margin: still low for telling, though no problem.
    w.disks.has("/nix", Ok(root_disk(24)));
    w.hub.look_at_space();
    assert_eq!(w.problems(), Vec::<String>::new());
    w.disks.has("/nix", Ok(root_disk(19)));
    w.hub.look_at_space();
    assert_eq!(w.told().len(), 1);
    // Past it, and down again.
    w.disks.has("/nix", Ok(root_disk(25)));
    w.hub.look_at_space();
    w.disks.has("/nix", Ok(root_disk(19)));
    w.hub.look_at_space();
    assert_eq!(w.told().len(), 2);
}

#[test]
fn a_tell_that_cannot_be_recorded_is_tried_again_at_the_next_look() {
    let w = watching();
    w.disks.has("/nix", Ok(root_disk(3)));
    w.log.full.store(true, Ordering::SeqCst);
    w.hub.look_at_space();
    w.hub.look_at_space();
    assert_eq!(w.told().len(), 0);
    // The disk is low all the same, and that it wasn't told is a problem too.
    let problems = w.problems();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(
        problems[1].starts_with("cannot tell the coordinator that / is low: "),
        "{problems:?}"
    );
    w.log.full.store(false, Ordering::SeqCst);
    w.hub.look_at_space();
    assert_eq!(w.told().len(), 1);
    assert_eq!(w.problems().len(), 1);
    w.hub.look_at_space();
    assert_eq!(w.told().len(), 1);
}

#[test]
fn a_tell_that_failed_is_no_problem_once_the_disk_has_enough() {
    let w = watching();
    w.disks.has("/nix", Ok(root_disk(3)));
    w.log.full.store(true, Ordering::SeqCst);
    w.hub.look_at_space();
    assert_eq!(w.problems().len(), 2);
    w.disks.has("/nix", Ok(root_disk(21)));
    w.hub.look_at_space();
    assert_eq!(w.problems(), Vec::<String>::new());
    assert_eq!(w.told().len(), 0);
}

#[test]
fn a_look_that_misses_a_low_disk_does_not_tell_again() {
    let w = watching();
    w.disks.has("/nix", Ok(root_disk(3)));
    w.hub.look_at_space();
    assert_eq!(w.told().len(), 1);
    w.disks.has("/nix", Err("/nix: Input/output error".into()));
    w.hub.look_at_space();
    assert_eq!(w.view().disks.len(), 1);
    w.disks.has("/nix", Ok(root_disk(3)));
    w.hub.look_at_space();
    assert_eq!(w.told().len(), 1);
}

#[test]
fn the_coordinator_hears_of_the_biggest_repos_on_the_disk() {
    let w = watching();
    w.disks
        .takes("/projects/mdma", Ok(tally(143, 80, &[30, 28])));
    w.disks
        .takes("/data/ludwig/homes/mdma", Ok(tally(3, 0, &[])));
    w.disks.takes("/projects/ludwig", Ok(tally(10, 2, &[])));
    w.hub.look_at_space();
    w.hub.measure_sizes();
    w.tick(12);
    w.disks.has("/projects/ludwig", Ok(home_disk(4)));
    w.disks.has("/projects/mdma", Ok(home_disk(4)));
    w.disks.has("/data/ludwig", Ok(home_disk(4)));
    w.hub.look_at_space();
    let told = w.told();
    assert_eq!(told.len(), 1, "{told:?}");
    let biggest = "mdma takes 146 GB: checkout 85 GB (builds 80 GB), 2 worktrees 58 GB, \
                   home 3 GB; measured 12 minutes ago; ludwig takes 10 GB: checkout 10 GB \
                   (builds 2 GB), home 0 MB; measured 12 minutes ago.";
    assert!(told[0].contains(biggest), "{}", told[0]);
    assert!(!told[0].contains("/nix"), "{}", told[0]);
}

#[test]
fn what_a_repo_takes_is_shown_with_it() {
    let w = watching();
    let mut mdma = tally(143, 80, &[30, 28]);
    mdma.unreadable = 2;
    w.disks.takes("/projects/mdma", Ok(mdma));
    w.disks
        .takes("/data/ludwig/homes/mdma", Ok(tally(3, 0, &[])));
    w.hub.measure_sizes();
    let view = w.view();
    let [ludwig, mdma] = &view.managed[..] else {
        panic!("two repos")
    };
    assert_eq!(
        mdma.disk.as_deref(),
        Some(
            "Takes at least 146 GB: checkout 85 GB (builds 80 GB), 2 worktrees 58 GB, \
             home 3 GB; measured 22 Dec 14:00"
        )
    );
    let ludwig_takes = "Takes 0 MB: checkout 0 MB, home 0 MB; measured 22 Dec 14:00";
    assert_eq!(ludwig.disk.as_deref(), Some(ludwig_takes));
}

#[test]
fn what_cannot_be_measured_is_a_problem() {
    let w = watching();
    w.disks
        .takes("/projects/mdma", Err("/projects/mdma: denied".into()));
    w.disks
        .has("/nix", Err("/nix: No such file or directory".into()));
    w.hub.look_at_space();
    w.hub.measure_sizes();
    assert_eq!(
        w.problems(),
        [
            "cannot tell how much room /nix has: /nix: No such file or directory",
            "cannot measure what mdma takes: /projects/mdma: denied",
        ]
    );
    w.hub.give_up_sizes();
    let given_up = "what the repos take was not measured since 22 Dec 14:00: the measuring \
                    takes too long";
    assert_eq!(w.problems().last().unwrap(), given_up);
}

#[test]
fn places_that_cannot_be_looked_at_are_no_disks() {
    let w = Watching::open(MemoryDisks::default(), MemoryDisks::default());
    w.hub.look_at_space();
    assert!(w.view().disks.is_empty());
    assert_eq!(w.problems().len(), 4);
    assert_eq!(w.told().len(), 0);
}

/// Never answers a measuring until the test lets it, and says when it is asked.
#[derive(Clone)]
struct SlowDisks(Arc<Mutex<(mpsc::Sender<()>, mpsc::Receiver<()>)>>);

impl disk::Disks for SlowDisks {
    fn space(&self, path: &Path) -> Result<Space, String> {
        Err(format!("{}: not here", path.display()))
    }

    fn size(&self, _: &Path, _: &disk::Stop) -> Result<Tally, String> {
        let (asked, answer) = &*self.0.lock().unwrap();
        asked.send(()).unwrap();
        answer.recv().unwrap();
        Ok(Tally::default())
    }
}

#[test]
fn nothing_else_waits_while_a_repo_is_measured() {
    let ((asked, was_asked), (answer, answered)) = (mpsc::channel(), mpsc::channel());
    let slow = SlowDisks(Arc::new(Mutex::new((asked, answered))));
    let w = Watching::open(slow, MemoryDisks::default());
    let speaker = Door::Shared
        .admit(
            Sender {
                id: "session-a".parse().unwrap(),
                dir: "/projects/ludwig".into(),
                repo: name("ludwig"),
            },
            &Bus::default(),
        )
        .unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| w.hub.measure_sizes());
        was_asked.recv().unwrap();
        w.hub.refresh();
        w.hub.look_at_space();
        w.hub
            .say(&speaker, None, "Measuring".into(), None, None)
            .unwrap();
        assert_eq!(w.view().bus.history.len(), 1);
        // The checkout and the home of each repo.
        for _ in 0..4 {
            answer.send(()).unwrap();
        }
    });
    assert!(w.view().managed[0].disk.is_some());
}

/// Walks until it is stopped, and says when it began.
struct EndlessDisks(Mutex<mpsc::Sender<()>>);

impl disk::Disks for EndlessDisks {
    fn space(&self, path: &Path) -> Result<Space, String> {
        Err(format!("{}: not here", path.display()))
    }

    fn size(&self, _: &Path, stop: &disk::Stop) -> Result<Tally, String> {
        self.0.lock().unwrap().send(()).unwrap();
        while !stop.is_stopped() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Err("given up after 7 entries".into())
    }
}

#[test]
fn a_measuring_that_is_given_up_ends() {
    let (began, has_begun) = mpsc::channel();
    let w = Watching::open(EndlessDisks(Mutex::new(began)), MemoryDisks::default());
    std::thread::scope(|scope| {
        let measuring = scope.spawn(|| w.hub.measure_sizes());
        has_begun.recv().unwrap();
        w.hub.give_up_sizes();
        measuring.join().unwrap();
    });
    // What the given-up walk found doesn't count.
    let given_up = "what the repos take was never measured: the measuring takes too long";
    assert_eq!(w.problems().last().map(String::as_str), Some(given_up));
    assert!(w.view().managed.iter().all(|repo| repo.disk.is_none()));
}
