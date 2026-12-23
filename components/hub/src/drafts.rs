//! What the operator wrote in the boxes of a question but didn't submit yet. Progress, not
//! facts: kept in a store of its own, so that it outlives a reload, another device and a
//! restart, and never in the log.

use std::collections::BTreeMap;
use std::io;
use std::sync::{Arc, Mutex};

use bus::{Bus, MessageId, PartNo, Refusal};

/// The drafts, by question and part; never a blank one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Drafts(BTreeMap<MessageId, BTreeMap<PartNo, String>>);

/// Why the drafts could not be read or kept.
#[derive(Debug, thiserror::Error)]
pub enum DraftsError {
    #[error("cannot read the drafts: {0}")]
    Read(io::Error),
    #[error("the drafts are not what Ludwig writes: {0}")]
    Unreadable(serde_json::Error),
    #[error("cannot keep the drafts: {0}")]
    Write(io::Error),
}

/// Where the drafts are kept, as the bytes of one JSON document.
pub trait DraftStore: Send {
    /// `None` if nothing was ever kept.
    fn read(&self) -> io::Result<Option<Vec<u8>>>;
    /// Replaces what was kept, in one step.
    fn write(&self, bytes: &[u8]) -> io::Result<()>;
}

/// Kept in memory, for tests; clones share what they keep.
#[derive(Debug, Clone, Default)]
pub struct MemoryDrafts(Arc<Mutex<Option<Vec<u8>>>>);

impl MemoryDrafts {
    fn kept(&self) -> std::sync::MutexGuard<'_, Option<Vec<u8>>> {
        self.0.lock().expect("a draft store panicked")
    }
}

impl DraftStore for MemoryDrafts {
    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        Ok(self.kept().clone())
    }

    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        *self.kept() = Some(bytes.to_vec());
        Ok(())
    }
}

/// A store that keeps nothing, until the hub is given one.
pub(crate) struct NoStore;

impl DraftStore for NoStore {
    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        Ok(None)
    }

    fn write(&self, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
}

impl Drafts {
    pub(crate) fn read(store: &dyn DraftStore) -> Result<Self, DraftsError> {
        match store.read().map_err(DraftsError::Read)? {
            None => Ok(Self::default()),
            Some(bytes) => {
                let read = serde_json::from_slice(&bytes).map_err(DraftsError::Unreadable)?;
                Ok(Self(read))
            }
        }
    }

    /// The drafts with the parts of `item` replaced by those given, blank ones left out,
    /// and without those of items that closed. Refused unless every part given is open.
    pub(crate) fn with(
        &self,
        bus: &Bus,
        item: MessageId,
        parts: Vec<(PartNo, String)>,
    ) -> Result<Self, Refusal> {
        bus.may_draft(item, parts.iter().map(|(part, _)| *part))?;
        let mut drafts = self.0.clone();
        drafts.retain(|id, _| bus.may_draft(*id, []).is_ok());
        let kept: BTreeMap<_, _> = parts
            .into_iter()
            .filter(|(_, text)| !text.trim().is_empty())
            .collect();
        if kept.is_empty() {
            drafts.remove(&item);
        } else {
            drafts.insert(item, kept);
        }
        Ok(Self(drafts))
    }

    pub(crate) fn write(&self, store: &dyn DraftStore) -> Result<(), DraftsError> {
        let bytes = serde_json::to_vec(&self.0).expect("drafts are plain data");
        store.write(&bytes).map_err(DraftsError::Write)
    }

    /// The draft of a part, if there is one.
    pub fn of(&self, item: MessageId, part: PartNo) -> Option<&str> {
        self.0.get(&item)?.get(&part).map(String::as_str)
    }
}
