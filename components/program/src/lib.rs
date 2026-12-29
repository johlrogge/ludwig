//! Finding another program and asking it something, within a time limit.

mod call;
mod shell;

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub use call::{CAP, CallError, MARGIN, Ran, call, call_with, run};
pub use shell::quoted;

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

/// Where nobody but root or Nix changes what a path leads to: all that an errand's box
/// sees of this computer's programs.
pub const FIXED: [&str; 2] = ["/nix/store", "/usr"];

/// The first place on the way from `path` through its links that is in `/nix/store` or
/// `/usr`, with its directory resolved: from there on, what it leads to can't change. `None`
/// if the way never gets there. A program that runs as more than one, as coreutils does,
/// tells which by its name: so the link that it is called by is kept, not where it ends.
pub fn unchanging(path: &Path) -> Option<PathBuf> {
    let mut at = path.to_owned();
    // As many links as the kernel follows.
    for _ in 0..40 {
        let dir = at.parent()?.canonicalize().ok()?;
        let here = dir.join(at.file_name()?);
        if FIXED.iter().any(|fixed| here.starts_with(fixed)) {
            return Some(here);
        }
        at = dir.join(fs::read_link(&here).ok()?);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_program_is_kept_where_its_links_first_reach_what_cant_change() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let env = Path::new("/usr/bin/env");
        symlink(env, root.join("direct")).unwrap();
        symlink("direct", root.join("chained")).unwrap();
        fs::create_dir(root.join("bin")).unwrap();
        symlink("../chained", root.join("bin/climbing")).unwrap();
        for link in ["direct", "chained", "bin/climbing"] {
            assert_eq!(unchanging(&root.join(link)).as_deref(), Some(env), "{link}");
        }
        assert_eq!(unchanging(env).as_deref(), Some(env));
        // Through a directory that is a link, as /bin is on some systems.
        symlink("/usr/bin", root.join("linked-bin")).unwrap();
        assert_eq!(
            unchanging(&root.join("linked-bin/env")).as_deref(),
            Some(env)
        );

        fs::write(root.join("plain"), "").unwrap();
        assert_eq!(unchanging(&root.join("plain")), None);
        symlink("plain", root.join("to-plain")).unwrap();
        assert_eq!(unchanging(&root.join("to-plain")), None);
        symlink("loop", root.join("loop")).unwrap();
        assert_eq!(unchanging(&root.join("loop")), None);
        // Up and out of /usr is where the link leads, never where its text starts.
        symlink("/usr/../tmp/x", root.join("out")).unwrap();
        assert_eq!(unchanging(&root.join("out")), None);
    }
}
