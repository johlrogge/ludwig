//! What the operator wrote in the boxes of a question but didn't submit yet. Progress, not
//! facts: kept in a store of its own, so that it outlives a reload, another device and a
//! restart, and never in the log.

use std::collections::BTreeMap;
use std::io;

use bus::{BadParts, Bus, LONGEST_ANSWER, MessageId, PartNo, Refusal};
use chrono::{DateTime, Utc};

use crate::store::{self, Store, move_away};

/// The name of the file that the daemon keeps them in.
const FILE: &str = "drafts.json";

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
    #[error("drafts are not kept: {0}; {how}", how = move_away(FILE))]
    Stuck(String),
    #[error("the drafts would take more than {} KiB: submit or clear some first", LARGEST_DRAFTS / 1024)]
    TooLarge,
}

/// The most bytes that all drafts together take.
pub const LARGEST_DRAFTS: usize = 256 * 1024;

/// The store and whether it may be written, held while it is written to: saves happen
/// one at a time, in the order of the drafts they write, and outside the hub's lock.
pub(crate) struct Keeper {
    pub(crate) store: Box<dyn Store>,
    /// Why it may not be written, if so.
    pub(crate) stuck: Option<String>,
}

impl Drafts {
    /// What `store` keeps. Drafts that it can't read are set aside, so that Ludwig starts
    /// without them; the problem says so, and where they are.
    pub(crate) fn open(
        store: Box<dyn Store>,
        now: DateTime<Utc>,
    ) -> (Self, Keeper, Option<String>) {
        let opened = store::open(&*store, now, "drafts", FILE);
        let keeper = Keeper {
            store,
            stuck: opened.stuck,
        };
        (Self(opened.value), keeper, opened.problem)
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
