//! The hub's locks. Every request needs the owner's lock, so a long hold holds up every
//! session: the daemon's output says which lock, for how long, and where it was taken.
//! Whoever records facts lets the owner's lock go while they are stored, since a disk can
//! take seconds to say that they are.

use std::ops::{Deref, DerefMut};
use std::panic::Location;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use bus::Fact;
use fact_log::{Log, LogError};

use crate::{Owner, Shared};

/// A hold this long is told.
pub const LONG: Duration = Duration::from_secs(1);

pub const OWNER: &str = "the hub's lock";
pub const LOG: &str = "the fact log";

/// A lock that is held, and since when.
pub(crate) struct Held<'a, T> {
    guard: MutexGuard<'a, T>,
    what: &'static str,
    at: &'static Location<'static>,
    since: Instant,
}

impl<'a, T> Held<'a, T> {
    #[track_caller]
    pub fn lock(mutex: &'a Mutex<T>, what: &'static str) -> Self {
        let at = Location::caller();
        let guard = mutex
            .lock()
            .unwrap_or_else(|_| panic!("a holder of {what} panicked"));
        Self {
            guard,
            what,
            at,
            since: Instant::now(),
        }
    }
}

impl<T> Drop for Held<'_, T> {
    fn drop(&mut self) {
        let held = self.since.elapsed();
        if held >= LONG {
            let (what, at) = (self.what, self.at);
            eprintln!("ludwig: {what} was held for {held:.1?}, taken at {at}");
        }
    }
}

impl<T> Deref for Held<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.guard
    }
}

impl<T> DerefMut for Held<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.guard
    }
}

/// Whoever records facts: one at a time, so that no other decision comes in between one
/// and the facts that it stores. It decides under the owner's lock, lets that go while the
/// facts are stored, and folds them in once they are. Meanwhile what only reads goes on,
/// and sees what was there before.
pub(crate) struct Writing<'a> {
    shared: &'a Shared,
    log: Held<'a, Box<dyn Log>>,
    /// `None` only while something is stored.
    owner: Option<Held<'a, Owner>>,
}

impl<'a> Writing<'a> {
    /// The log's lock first, then the owner's: nothing takes them the other way round.
    #[track_caller]
    pub fn begin(shared: &'a Shared) -> Self {
        let log = Held::lock(&shared.log, LOG);
        let owner = Some(Held::lock(&shared.owner, OWNER));
        Self { shared, log, owner }
    }

    /// Store the facts, and only then fold them in: if they can't be stored, nothing
    /// changes.
    #[track_caller]
    pub fn record(&mut self, facts: Vec<Fact>) -> Result<(), LogError> {
        if facts.is_empty() {
            return Ok(());
        }
        self.unlocked(|log| log.append(&facts))?;
        self.apply(facts);
        Ok(())
    }

    /// Do what waits for the disk without the owner's lock.
    #[track_caller]
    pub fn unlocked<R>(&mut self, work: impl FnOnce(&mut dyn Log) -> R) -> R {
        self.owner = None;
        let done = work(&mut **self.log);
        self.owner = Some(Held::lock(&self.shared.owner, OWNER));
        done
    }
}

impl Deref for Writing<'_> {
    type Target = Owner;

    fn deref(&self) -> &Owner {
        self.owner.as_deref().expect("the owner's lock is held")
    }
}

impl DerefMut for Writing<'_> {
    fn deref_mut(&mut self) -> &mut Owner {
        self.owner.as_deref_mut().expect("the owner's lock is held")
    }
}
