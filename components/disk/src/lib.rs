//! How much room a disk has left, and how much a directory takes of it. Nothing here is a
//! fact: it is looked at again and again, and kept in memory.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub use repos::Bytes;

/// The file that marks a directory as a cache that can be made again, such as Cargo's
/// `target`: <https://bford.info/cachedir/>.
const CACHEDIR_TAG: &str = "CACHEDIR.TAG";

/// The size of a block in `st_blocks`, whatever the file system's own.
const BLOCK: u64 = 512;

/// What a disk has, as one path on it sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Space {
    /// Tells the disk apart from others: every path on it has this device.
    pub device: u64,
    /// Where it is mounted: the highest directory above the path on the same device.
    pub mount: PathBuf,
    /// What a program that isn't root can still write.
    pub free: Bytes,
    pub size: Bytes,
}

/// What a directory takes of its disk: the blocks of every file and directory in it, each
/// counted once however many hard links it has, never following a symlink nor going into
/// another disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tally {
    pub total: Bytes,
    /// In directories that are caches, with a `CACHEDIR.TAG`, outside the worktrees.
    pub builds: Bytes,
    /// The worktrees that its git lists, which are in the directory, and what each takes.
    /// Part of the total.
    pub worktrees: Vec<(PathBuf, Bytes)>,
    /// The files and directories that couldn't be read: the total is at least what it says.
    pub unreadable: usize,
}

impl Tally {
    /// What the worktrees take together.
    pub fn in_worktrees(&self) -> Bytes {
        Bytes(self.worktrees.iter().map(|(_, bytes)| bytes.0).sum())
    }
}

/// Where the disks are looked at. A look takes its time: a directory with millions of files
/// takes seconds to walk.
pub trait Disks: Send + Sync {
    /// The disk that `path` is on.
    fn space(&self, path: &Path) -> Result<Space, String>;
    /// What `dir` takes of its disk. A directory that isn't there takes nothing.
    fn size(&self, dir: &Path) -> Result<Tally, String>;
}

/// This computer's.
#[derive(Debug, Clone, Copy, Default)]
pub struct OsDisks;

impl Disks for OsDisks {
    fn space(&self, path: &Path) -> Result<Space, String> {
        let at = |e: io::Error| format!("{}: {e}", path.display());
        let device = fs::metadata(path).map_err(at)?.dev();
        let vfs = rustix::fs::statvfs(path).map_err(|e| at(e.into()))?;
        Ok(Space {
            device,
            mount: mount_of(path, device),
            free: Bytes(vfs.f_bavail.saturating_mul(vfs.f_frsize)),
            size: Bytes(vfs.f_blocks.saturating_mul(vfs.f_frsize)),
        })
    }

    fn size(&self, dir: &Path) -> Result<Tally, String> {
        walk(dir).map_err(|e| format!("{}: {e}", dir.display()))
    }
}

fn mount_of(path: &Path, device: u64) -> PathBuf {
    let mut at = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    while let Some(parent) = at.parent() {
        let same = fs::metadata(parent).is_ok_and(|meta| meta.dev() == device);
        if !same {
            break;
        }
        at = parent.to_owned();
    }
    at
}

/// Where the blocks of a directory go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bucket {
    Main,
    Build,
    Worktree(usize),
}

fn walk(root: &Path) -> io::Result<Tally> {
    let meta = match fs::metadata(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Tally::default()),
        meta => meta?,
    };
    let device = meta.dev();
    let trees = worktrees(root);
    let mut counted = Counted {
        worktrees: vec![0; trees.len()],
        ..Counted::default()
    };
    let mut seen = HashSet::new();
    let bucket = bucket_of(root, Bucket::Main, &trees);
    counted.add(&meta, bucket);
    let mut dirs = Vec::new();
    if meta.is_dir() {
        dirs.push((root.to_owned(), bucket));
    }
    while let Some((dir, within)) = dirs.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            counted.unreadable += 1;
            continue;
        };
        for entry in entries {
            // Not followed: a symlink is counted as itself.
            let Ok(meta) = entry.and_then(|entry| Ok((entry.path(), entry.metadata()?))) else {
                counted.unreadable += 1;
                continue;
            };
            let (path, meta) = meta;
            if meta.dev() != device {
                continue;
            }
            // A directory has no hard links of its own.
            if !meta.is_dir() && meta.nlink() > 1 && !seen.insert(meta.ino()) {
                continue;
            }
            let bucket = match meta.is_dir() {
                true => bucket_of(&path, within, &trees),
                false => within,
            };
            counted.add(&meta, bucket);
            if meta.is_dir() {
                dirs.push((path, bucket));
            }
        }
    }
    let worktrees = trees.into_iter().zip(counted.worktrees);
    Ok(Tally {
        total: Bytes(counted.total),
        builds: Bytes(counted.builds),
        worktrees: worktrees.map(|(dir, bytes)| (dir, Bytes(bytes))).collect(),
        unreadable: counted.unreadable,
    })
}

#[derive(Default)]
struct Counted {
    total: u64,
    builds: u64,
    worktrees: Vec<u64>,
    unreadable: usize,
}

impl Counted {
    fn add(&mut self, meta: &Metadata, bucket: Bucket) {
        let bytes = meta.blocks().saturating_mul(BLOCK);
        self.total += bytes;
        match bucket {
            Bucket::Main => {}
            Bucket::Build => self.builds += bytes,
            Bucket::Worktree(n) => self.worktrees[n] += bytes,
        }
    }
}

/// A directory in a worktree belongs to it, and one in a build to that; any other is a
/// worktree, a build or neither by itself.
fn bucket_of(dir: &Path, within: Bucket, trees: &[PathBuf]) -> Bucket {
    if within != Bucket::Main {
        return within;
    }
    if let Some(n) = trees.iter().position(|tree| tree == dir) {
        return Bucket::Worktree(n);
    }
    let tagged = fs::symlink_metadata(dir.join(CACHEDIR_TAG)).is_ok_and(|meta| meta.is_file());
    match tagged {
        true => Bucket::Build,
        false => Bucket::Main,
    }
}

/// The worktrees in `root` that its git lists, each by the path the walk reaches it at:
/// `.git/worktrees/*/gitdir` names each one's `.git`. Read as files; no git is run.
fn worktrees(root: &Path) -> Vec<PathBuf> {
    let Ok(listed) = fs::read_dir(root.join(".git").join("worktrees")) else {
        return Vec::new();
    };
    let real = root.canonicalize().ok();
    let under = |tree: PathBuf| {
        let rest = tree.strip_prefix(root).ok().map(Path::to_owned);
        let real = real.as_deref();
        let rest = rest.or_else(|| Some(tree.strip_prefix(real?).ok()?.to_owned()))?;
        // The repo's own directory is no worktree of it.
        (rest != Path::new("")).then(|| root.join(rest))
    };
    let mut trees: Vec<_> = listed
        .filter_map(Result::ok)
        .filter_map(|entry| fs::read_to_string(entry.path().join("gitdir")).ok())
        .filter_map(|gitdir| Some(Path::new(gitdir.trim()).parent()?.to_owned()))
        .filter_map(under)
        .collect();
    trees.sort();
    trees.dedup();
    trees
}

/// Disks as a test says they are, and as it changes them; clones share them. A place it
/// doesn't know isn't there.
#[derive(Debug, Clone, Default)]
pub struct MemoryDisks(Arc<Mutex<Known>>);

#[derive(Debug, Default)]
struct Known {
    spaces: BTreeMap<PathBuf, Result<Space, String>>,
    sizes: BTreeMap<PathBuf, Result<Tally, String>>,
}

impl MemoryDisks {
    /// From now on `path` is on a disk with this space, or can't be looked at.
    pub fn has(&self, path: impl Into<PathBuf>, space: Result<Space, String>) {
        let mut known = self.0.lock().expect("a test panicked");
        known.spaces.insert(path.into(), space);
    }

    /// From now on `dir` takes this, or can't be measured.
    pub fn takes(&self, dir: impl Into<PathBuf>, tally: Result<Tally, String>) {
        let mut known = self.0.lock().expect("a test panicked");
        known.sizes.insert(dir.into(), tally);
    }
}

impl Disks for MemoryDisks {
    fn space(&self, path: &Path) -> Result<Space, String> {
        let known = self.0.lock().expect("a test panicked");
        let missing = || Err(format!("{}: No such file or directory", path.display()));
        known.spaces.get(path).cloned().unwrap_or_else(missing)
    }

    fn size(&self, dir: &Path) -> Result<Tally, String> {
        let known = self.0.lock().expect("a test panicked");
        known
            .sizes
            .get(dir)
            .cloned()
            .unwrap_or(Ok(Tally::default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// What `path` itself takes.
    fn blocks(path: &Path) -> u64 {
        fs::symlink_metadata(path).unwrap().blocks() * BLOCK
    }

    fn file(path: &Path, bytes: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![7; bytes]).unwrap();
    }

    #[test]
    fn a_hard_link_is_counted_once() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a");
        file(&a, 64 * 1024);
        let before = OsDisks.size(root.path()).unwrap().total;
        fs::hard_link(&a, root.path().join("b")).unwrap();
        let after = OsDisks.size(root.path()).unwrap();
        assert_eq!(after.total, before);
        assert!(after.total.0 >= blocks(&a));
    }

    #[test]
    fn a_symlink_is_not_followed() {
        let root = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        file(&elsewhere.path().join("big"), 256 * 1024);
        let link = root.path().join("link");
        symlink(elsewhere.path(), &link).unwrap();
        let tally = OsDisks.size(root.path()).unwrap();
        assert_eq!(tally.total.0, blocks(root.path()) + blocks(&link));
    }

    #[test]
    fn a_tagged_directory_is_a_build() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        file(&target.join(CACHEDIR_TAG), 43);
        file(&target.join("debug/deps/big"), 128 * 1024);
        file(&root.path().join("src/lib.rs"), 4096);
        let tally = OsDisks.size(root.path()).unwrap();
        let build = [
            target.clone(),
            target.join(CACHEDIR_TAG),
            target.join("debug"),
            target.join("debug/deps"),
            target.join("debug/deps/big"),
        ];
        assert_eq!(tally.builds.0, build.iter().map(|p| blocks(p)).sum::<u64>());
        assert!(tally.total > tally.builds);
        assert_eq!(tally.worktrees, []);
    }

    #[test]
    fn the_worktrees_that_git_lists_are_counted_apart() {
        let root = tempfile::tempdir().unwrap();
        let git = root.path().join(".git");
        let tree = root.path().join(".claude/worktrees/agent-1");
        let outside = tempfile::tempdir().unwrap();
        for (name, at) in [("agent-1", &tree), ("other", &outside.path().to_owned())] {
            let gitdir = format!("{}\n", at.join(".git").display());
            file(&git.join("worktrees").join(name).join("gitdir"), 0);
            fs::write(git.join("worktrees").join(name).join("gitdir"), gitdir).unwrap();
        }
        file(&tree.join(".git"), 10);
        file(&tree.join("target").join(CACHEDIR_TAG), 43);
        file(&tree.join("target/big"), 128 * 1024);
        let tally = OsDisks.size(root.path()).unwrap();
        let [(dir, bytes)] = tally.worktrees.as_slice() else {
            panic!("one worktree, not {:?}", tally.worktrees);
        };
        assert_eq!(*dir, tree);
        assert!(bytes.0 >= blocks(&tree.join("target/big")));
        // Its build is its own, and no build of the repo's.
        assert_eq!(tally.builds, Bytes(0));
        assert!(tally.total > *bytes);
    }

    #[test]
    fn what_cannot_be_read_is_counted() {
        let root = tempfile::tempdir().unwrap();
        let closed = root.path().join("closed");
        file(&closed.join("secret"), 4096);
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        let tally = OsDisks.size(root.path());
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        // Root reads it anyway.
        let root_reads = rustix::process::geteuid().is_root();
        assert_eq!(tally.unwrap().unreadable, usize::from(!root_reads));
    }

    #[test]
    fn a_directory_that_is_not_there_takes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let gone = root.path().join("gone");
        assert_eq!(OsDisks.size(&gone), Ok(Tally::default()));
    }

    #[test]
    fn the_space_is_that_of_the_disk_the_path_is_on() {
        let root = tempfile::tempdir().unwrap();
        let space = OsDisks.space(root.path()).unwrap();
        assert!(space.free <= space.size && space.size.0 > 0);
        assert!(
            root.path()
                .canonicalize()
                .unwrap()
                .starts_with(&space.mount)
        );
        let device = fs::metadata(&space.mount).unwrap().dev();
        assert_eq!(device, space.device);
        let gone = OsDisks.space(&root.path().join("gone")).unwrap_err();
        assert!(gone.contains("gone"), "{gone}");
    }
}
