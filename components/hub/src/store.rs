//! Where the hub keeps what is progress, not facts, across restarts: each a small JSON
//! document of its own, such as the operator's drafts.

use std::io;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;

/// Where one document is kept, as its bytes.
pub trait Store: Send {
    /// `None` if nothing was ever kept.
    fn read(&self) -> io::Result<Option<Vec<u8>>>;
    /// Replaces what was kept, in one step.
    fn write(&self, bytes: &[u8]) -> io::Result<()>;
    /// Moves what is kept out of the way, under a name that says it could not be read at
    /// `at`. An error only if it wasn't moved.
    fn set_aside(&self, at: DateTime<Utc>) -> io::Result<SetAside>;
}

/// A document that could not be read, moved out of the way.
#[derive(Debug)]
pub struct SetAside {
    /// The name it got.
    pub name: String,
    /// Why the move may not outlive a crash, if so: it is done all the same.
    pub unsynced: Option<io::Error>,
}

/// The name of a document named `name` that could not be read at `at`.
pub fn unreadable_name(name: &str, at: DateTime<Utc>) -> String {
    format!("{name}.unreadable-{}", at.format("%Y%m%dT%H%M%SZ"))
}

/// Kept in memory, for tests; clones share what they keep.
#[derive(Debug, Clone)]
pub struct MemoryStore {
    name: &'static str,
    kept: Arc<Mutex<Kept>>,
}

#[derive(Debug, Default)]
struct Kept {
    bytes: Option<Vec<u8>>,
    /// What was set aside, by the name it got.
    aside: Vec<(String, Vec<u8>)>,
}

impl MemoryStore {
    /// Empty; what it sets aside is named after `name`.
    pub fn named(name: &'static str) -> Self {
        Self {
            name,
            kept: Arc::default(),
        }
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().expect("a store panicked")
    }

    /// What was set aside, by the name it got.
    pub fn set_aside_so_far(&self) -> Vec<(String, Vec<u8>)> {
        self.kept().aside.clone()
    }
}

impl Store for MemoryStore {
    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        Ok(self.kept().bytes.clone())
    }

    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        self.kept().bytes = Some(bytes.to_vec());
        Ok(())
    }

    fn set_aside(&self, at: DateTime<Utc>) -> io::Result<SetAside> {
        let mut kept = self.kept();
        let name = unreadable_name(self.name, at);
        let bytes = kept.bytes.take().unwrap_or_default();
        kept.aside.push((name.clone(), bytes));
        Ok(SetAside {
            name,
            unsynced: None,
        })
    }
}

/// The stores of the hub.
pub struct Stores {
    /// The operator's drafts.
    pub drafts: Box<dyn Store>,
    /// The color that each repo was given.
    pub colors: Box<dyn Store>,
}

impl Stores {
    /// Each in memory, empty.
    pub fn in_memory() -> Self {
        Self {
            drafts: Box::new(MemoryStore::named("drafts")),
            colors: Box::new(MemoryStore::named("colors")),
        }
    }
}

/// A document as read from its store.
pub(crate) struct Opened<T> {
    /// What was kept; the default if nothing was, or if it couldn't be read.
    pub(crate) value: T,
    /// Why the store may not be written, if so: what it keeps could neither be read nor
    /// set aside, and a write would replace it.
    pub(crate) stuck: Option<String>,
    /// What to tell the operator, if anything.
    pub(crate) problem: Option<String>,
}

/// What `store` keeps of `what`, the name of the document in `file`. What it can't read is
/// set aside, so that Ludwig starts without it; the problem says so, and where it is.
pub(crate) fn open<T: DeserializeOwned + Default>(
    store: &dyn Store,
    now: DateTime<Utc>,
    what: &str,
    file: &str,
) -> Opened<T> {
    let read = store
        .read()
        .map_err(|e| e.to_string())
        .and_then(|bytes| match bytes {
            None => Ok(T::default()),
            Some(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
        });
    let why = match read {
        Ok(value) => {
            return Opened {
                value,
                stuck: None,
                problem: None,
            };
        }
        Err(why) => why,
    };
    let (stuck, problem) = match store.set_aside(now) {
        Ok(SetAside { name, unsynced }) => {
            let unsynced = unsynced.map_or(String::new(), |e| {
                format!("; the move may not outlive a crash: {e}")
            });
            let problem = format!(
                "the {what} could not be read, so Ludwig started without them; they are kept as {name}: {why}{unsynced}"
            );
            (None, problem)
        }
        Err(e) => {
            let stuck = format!("the {what} could not be read ({why}), nor set aside ({e})");
            let problem = format!("{stuck}, so Ludwig keeps no {what}: {}", move_away(file));
            (Some(stuck), problem)
        }
    };
    Opened {
        value: T::default(),
        stuck,
        problem: Some(problem),
    }
}

/// What the operator does about a document in `file` that can neither be read nor set
/// aside.
pub(crate) fn move_away(file: &str) -> String {
    format!("move {file} out of Ludwig's data directory and restart Ludwig")
}
