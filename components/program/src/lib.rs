//! Finding another program and asking it something, within a time limit.

mod call;

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub use call::{CAP, CallError, Ran, call, call_with, run};

/// A program by its full path, if it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    name: &'static str,
    path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{0} is not on the PATH of the ludwig daemon")]
pub struct Missing(&'static str);

impl Program {
    /// `path` is the daemon's `PATH`.
    pub fn find(name: &'static str, path: &OsStr) -> Self {
        let path = on_path(name, path);
        Self { name, path }
    }

    pub fn path(&self) -> Result<&Path, Missing> {
        self.path.as_deref().ok_or(Missing(self.name))
    }
}

/// Where `name` is in the first directory of `path` that has it, as `PATH` is searched.
/// Directories that aren't absolute are skipped: they depend on where one stands.
pub fn on_path(name: &str, path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|file| is_program(file))
}

fn is_program(file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
}
