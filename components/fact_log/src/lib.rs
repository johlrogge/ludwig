//! Where facts are stored. [`FileLog`] and [`MemoryLog`] differ only in storage.

mod file;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use bus::Fact;
use stainless_facts::{ReadError, StoreError};

pub use file::FileLog;

pub trait Log: Send {
    /// Every stored fact, oldest first.
    fn read(&self) -> Result<Vec<Fact>, LogError>;

    /// Store all the facts, or fail and store none of them.
    fn append(&mut self, facts: &[Fact]) -> Result<(), LogError>;
}

#[derive(Debug, thiserror::Error)]
pub enum LogError {
    #[error("{}: another ludwig daemon is using this log", .0.display())]
    InUse(PathBuf),
    #[error("cannot open the log {}: {cause}", .path.display())]
    Open {
        path: PathBuf,
        cause: std::io::Error,
    },
    #[error("{}, line {line}: {cause}", .path.display())]
    Read {
        path: PathBuf,
        line: usize,
        cause: ReadError,
    },
    #[error("cannot write to the log: {0}")]
    Write(StoreError),
    #[error(
        "an earlier write to the log failed halfway and could not be undone; restart the daemon"
    )]
    Broken,
}

/// A log that lives as long as its clones do. Clones are the same log, so a clone
/// stands in for reopening a file.
#[derive(Debug, Clone, Default)]
pub struct MemoryLog(Arc<Mutex<Vec<Fact>>>);

impl Log for MemoryLog {
    fn read(&self) -> Result<Vec<Fact>, LogError> {
        Ok(self.0.lock().expect("no panic while locked").clone())
    }

    fn append(&mut self, facts: &[Fact]) -> Result<(), LogError> {
        self.0
            .lock()
            .expect("no panic while locked")
            .extend_from_slice(facts);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bus::{Bus, Door, Sender};

    pub(crate) fn status(text: &str) -> Vec<Fact> {
        let sender = Sender {
            id: "session-a".parse().unwrap(),
            dir: "/projects/ludwig".into(),
            repo: "ludwig".parse().unwrap(),
        };
        let now = "2026-12-21T11:00:00Z".parse().unwrap();
        let bus = Bus::default();
        let speaker = Door::Shared.admit(sender, &bus).unwrap();
        bus.say(&speaker, None, text.into(), None, now).unwrap().1
    }

    /// What every log does; `open` opens the same one each time.
    fn facts_are_there_after_reopening<L: Log>(open: impl Fn() -> L) {
        let (first, second) = (status("one"), status("two"));
        let mut log = open();
        assert_eq!(log.read().unwrap(), []);
        log.append(&first).unwrap();
        log.append(&second).unwrap();
        assert_eq!(
            log.read().unwrap(),
            [first.clone(), second.clone()].concat()
        );
        drop(log);
        assert_eq!(open().read().unwrap(), [first, second].concat());
    }

    #[test]
    fn memory_keeps_facts() {
        let log = MemoryLog::default();
        facts_are_there_after_reopening(|| log.clone());
    }

    #[test]
    fn a_file_keeps_facts() {
        let dir = tempfile::tempdir().unwrap();
        facts_are_there_after_reopening(|| FileLog::open(dir.path()).unwrap());
    }
}
