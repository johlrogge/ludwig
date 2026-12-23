//! What the operator wrote in the boxes of a question but didn't submit yet. Progress, not
//! facts: kept in a store of its own, so that it outlives a reload, another device and a
//! restart, and never in the log.

use std::collections::BTreeMap;
use std::io;
use std::sync::{Arc, Mutex};

use bus::{BadParts, Bus, LONGEST_ANSWER, MessageId, PartNo, Refusal};
use chrono::{DateTime, Utc};

/// The drafts, by question and part; never a blank one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Drafts(BTreeMap<MessageId, BTreeMap<PartNo, String>>);

/// Why a draft was not kept.
#[derive(Debug, thiserror::Error)]
pub enum DraftsError {
    #[error("cannot keep the drafts: {0}")]
    Write(io::Error),
    /// The drafts that were there could neither be read nor set aside: a save would
    /// replace them.
    #[error("drafts are not kept: {0}; {MOVE_AWAY}")]
    Stuck(String),
    #[error("the drafts would take more than {} KiB: submit or clear some first", LARGEST_DRAFTS / 1024)]
    TooLarge,
}

/// What the operator does about drafts that can neither be read nor set aside.
const MOVE_AWAY: &str = "move drafts.json out of Ludwig's data directory and restart Ludwig";

/// Drafts that could not be read, moved out of the way.
#[derive(Debug)]
pub struct SetAside {
    /// The name they got.
    pub name: String,
    /// Why the move may not outlive a crash, if so: it is done all the same.
    pub unsynced: Option<io::Error>,
}

/// The most bytes that all drafts together take.
pub const LARGEST_DRAFTS: usize = 256 * 1024;

/// Where the drafts are kept, as the bytes of one JSON document.
pub trait DraftStore: Send {
    /// `None` if nothing was ever kept.
    fn read(&self) -> io::Result<Option<Vec<u8>>>;
    /// Replaces what was kept, in one step.
    fn write(&self, bytes: &[u8]) -> io::Result<()>;
    /// Moves what is kept out of the way, under a name that says it could not be read at
    /// `at`. An error only if it wasn't moved.
    fn set_aside(&self, at: DateTime<Utc>) -> io::Result<SetAside>;
}

/// Kept in memory, for tests; clones share what they keep.
#[derive(Debug, Clone, Default)]
pub struct MemoryDrafts(Arc<Mutex<Kept>>);

#[derive(Debug, Default)]
struct Kept {
    bytes: Option<Vec<u8>>,
    /// What was set aside, by the name it got.
    aside: Vec<(String, Vec<u8>)>,
}

impl MemoryDrafts {
    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.0.lock().expect("a draft store panicked")
    }

    /// What was set aside, by the name it got.
    pub fn set_aside_so_far(&self) -> Vec<(String, Vec<u8>)> {
        self.kept().aside.clone()
    }
}

impl DraftStore for MemoryDrafts {
    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        Ok(self.kept().bytes.clone())
    }

    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        self.kept().bytes = Some(bytes.to_vec());
        Ok(())
    }

    fn set_aside(&self, at: DateTime<Utc>) -> io::Result<SetAside> {
        let mut kept = self.kept();
        let name = unreadable_name("drafts", at);
        let bytes = kept.bytes.take().unwrap_or_default();
        kept.aside.push((name.clone(), bytes));
        Ok(SetAside {
            name,
            unsynced: None,
        })
    }
}

/// The name of drafts that could not be read at `at`, after the name they had.
pub fn unreadable_name(name: &str, at: DateTime<Utc>) -> String {
    format!("{name}.unreadable-{}", at.format("%Y%m%dT%H%M%SZ"))
}

/// The store and whether it may be written, held while it is written to: saves happen
/// one at a time, in the order of the drafts they write, and outside the hub's lock.
pub(crate) struct Keeper {
    pub(crate) store: Box<dyn DraftStore>,
    /// Why it may not be written, if so.
    pub(crate) stuck: Option<String>,
}

impl Drafts {
    /// What `store` keeps. Drafts that it can't read are set aside, so that Ludwig starts
    /// without them; the problem says so, and where they are.
    pub(crate) fn open(
        store: Box<dyn DraftStore>,
        now: DateTime<Utc>,
    ) -> (Self, Keeper, Option<String>) {
        let read = store
            .read()
            .map_err(|e| e.to_string())
            .and_then(|bytes| match bytes {
                None => Ok(Self::default()),
                Some(bytes) => serde_json::from_slice(&bytes)
                    .map(Self)
                    .map_err(|e| e.to_string()),
            });
        let why = match read {
            Ok(drafts) => return (drafts, Keeper { store, stuck: None }, None),
            Err(why) => why,
        };
        let (stuck, problem) = match store.set_aside(now) {
            Ok(SetAside { name, unsynced }) => {
                let unsynced = unsynced.map_or(String::new(), |e| {
                    format!("; the move may not outlive a crash: {e}")
                });
                let problem = format!(
                    "the drafts could not be read, so Ludwig started without them; they are kept as {name}: {why}{unsynced}"
                );
                (None, problem)
            }
            Err(e) => {
                let stuck = format!("the drafts could not be read ({why}), nor set aside ({e})");
                let problem = format!("{stuck}, so Ludwig keeps no drafts: {MOVE_AWAY}");
                (Some(stuck), problem)
            }
        };
        (Self::default(), Keeper { store, stuck }, Some(problem))
    }

    /// The drafts with each part given in place of the one kept, a blank one being none,
    /// and the other parts as they were; without those of parts that were answered or
    /// questions that closed. Refused unless every part given is open.
    pub(crate) fn with(
        &self,
        bus: &Bus,
        item: MessageId,
        parts: Vec<(PartNo, String)>,
    ) -> Result<Self, Refusal> {
        bus.may_draft(item, parts.iter().map(|(part, _)| *part))?;
        let long = parts
            .iter()
            .find(|(_, text)| text.chars().count() > LONGEST_ANSWER);
        if let Some((part, _)) = long {
            return Err(BadParts::DraftTooLong(*part).into());
        }
        let mut drafts = self.0.clone();
        let of_item = drafts.entry(item).or_default();
        for (part, text) in parts {
            if text.trim().is_empty() {
                of_item.remove(&part);
            } else {
                of_item.insert(part, text);
            }
        }
        for (id, of_item) in &mut drafts {
            of_item.retain(|part, _| bus.may_draft(*id, [*part]).is_ok());
        }
        drafts.retain(|_, of_item| !of_item.is_empty());
        Ok(Self(drafts))
    }

    /// As they are kept, in place of `before`; refused if they take more than
    /// [`LARGEST_DRAFTS`] and more than `before`: what makes them smaller always goes.
    pub(crate) fn to_bytes(&self, before: &Self) -> Result<Vec<u8>, DraftsError> {
        let bytes = Self::bytes_of(self);
        if bytes.len() > LARGEST_DRAFTS && bytes.len() > Self::bytes_of(before).len() {
            return Err(DraftsError::TooLarge);
        }
        Ok(bytes)
    }

    fn bytes_of(drafts: &Self) -> Vec<u8> {
        serde_json::to_vec(&drafts.0).expect("drafts are plain data")
    }

    /// The draft of a part, if there is one.
    pub fn of(&self, item: MessageId, part: PartNo) -> Option<&str> {
        self.0.get(&item)?.get(&part).map(String::as_str)
    }
}
