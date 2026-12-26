//! How much room a disk has left, and how much a directory takes of it. Nothing here is a
//! fact: it is looked at again and again, and kept in memory.
//! A directory is a repo's, which its session writes, so the walk follows no symlink, reads
//! no file but the small ones that git keeps for its worktrees, and can be stopped.

use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::ffi::{CStr, CString, OsStr};
use std::fs;
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, Stat};

pub use repos::Bytes;

/// The file that marks a directory as a cache that can be made again, such as Cargo's
/// `target`: <https://bford.info/cachedir/>.
const CACHEDIR_TAG: &str = "CACHEDIR.TAG";

/// The size of a block in `st_blocks`, whatever the file system's own.
const BLOCK: u64 = 512;

/// The most directories and hard-linked files that a walk tells apart, so that what it keeps
/// in memory is bounded.
pub const MOST_SEEN: usize = 1 << 20;

/// The deepest that a walk goes: it keeps a directory open for each level above the one
/// it reads, so this bounds the descriptors that it holds.
pub const MOST_DEPTH: usize = 256;

/// How many entries a walk reads between looks at whether it is stopped.
const STOP_EVERY: usize = 4096;

/// The most worktrees that are read, and the most bytes of each one's `gitdir`.
const MOST_WORKTREES: usize = 1000;
const MOST_GITDIR: u64 = 4096;

/// A directory, opened where it is, never through a symlink.
const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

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
    /// The files and directories that couldn't be read, and the hard-linked files past
    /// [`MOST_SEEN`], which aren't counted: the total is at least what it says.
    pub unreadable: usize,
}

impl Tally {
    /// What the worktrees take together.
    pub fn in_worktrees(&self) -> Bytes {
        Bytes(self.worktrees.iter().map(|(_, bytes)| bytes.0).sum())
    }
}

/// Tells a walk to end: it ends at its next directory, with an error. Clones share it.
#[derive(Debug, Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Where the disks are looked at. A look takes its time: a directory with millions of files
/// takes seconds to walk.
pub trait Disks: Send + Sync {
    /// The disk that `path` is on.
    fn space(&self, path: &Path) -> Result<Space, String>;
    /// What `dir` takes of its disk, unless `stop` says to end first. A directory that
    /// isn't there takes nothing.
    fn size(&self, dir: &Path, stop: &Stop) -> Result<Tally, String>;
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

    fn size(&self, dir: &Path, stop: &Stop) -> Result<Tally, String> {
        walk(dir, stop).map_err(|e| format!("{}: {e}", dir.display()))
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

/// A number of a `stat`, whose types differ between architectures.
fn n<T: TryInto<u64>>(number: T) -> u64 {
    number.try_into().unwrap_or(0)
}

fn is_dir(stat: &Stat) -> bool {
    FileType::from_raw_mode(stat.st_mode) == FileType::Directory
}

fn identity(stat: &Stat) -> (u64, u64) {
    (n(stat.st_dev), n(stat.st_ino))
}

/// Where the blocks of a directory go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bucket {
    Main,
    Build,
    Worktree(usize),
}

/// A directory that was found and not walked yet: by its name in its parent, which stays
/// open, and as it was when it was found.
struct Found {
    parent: Rc<Held>,
    name: CString,
    stat: Stat,
    path: PathBuf,
    within: Bucket,
    /// Below the root.
    depth: usize,
}

/// A directory that is kept open for the directories found in it.
struct Held {
    fd: OwnedFd,
    open: Rc<Open>,
}

/// How many directories a walk keeps open, now and at most.
#[derive(Default)]
struct Open {
    now: Cell<usize>,
    most: Cell<usize>,
}

impl Held {
    fn new(fd: OwnedFd, open: &Rc<Open>) -> Self {
        let now = open.now.get() + 1;
        open.now.set(now);
        open.most.set(open.most.get().max(now));
        Self {
            fd,
            open: open.clone(),
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.open.now.set(self.open.now.get() - 1);
    }
}

/// Whether an error means that the daemon has no descriptors left, which every other part
/// of it needs too: then the walk ends.
fn exhausted(error: rustix::io::Errno) -> bool {
    [rustix::io::Errno::MFILE, rustix::io::Errno::NFILE].contains(&error)
}

struct Walk {
    device: u64,
    trees: Vec<PathBuf>,
    counted: Counted,
    /// The directories and hard-linked files counted so far.
    seen: HashSet<(u64, u64)>,
    entries: usize,
    stop: Stop,
    open: Rc<Open>,
}

fn walk(root: &Path, stop: &Stop) -> io::Result<Tally> {
    walk_counting(root, stop).0
}

/// The walk, and the most directories it kept open at once.
fn walk_counting(root: &Path, stop: &Stop) -> (io::Result<Tally>, usize) {
    let open = Rc::new(Open::default());
    let walked = walk_with(root, stop, &open);
    (walked, open.most.get())
}

fn walk_with(root: &Path, stop: &Stop, open: &Rc<Open>) -> io::Result<Tally> {
    // The operator's path, which is followed; nothing under it is.
    let flags = OFlags::RDONLY | OFlags::CLOEXEC;
    let fd = match rustix::fs::open(root, flags, Mode::empty()) {
        Err(rustix::io::Errno::NOENT) => return Ok(Tally::default()),
        opened => opened?,
    };
    let stat = rustix::fs::fstat(&fd)?;
    let trees = worktrees(root);
    let mut walk = Walk {
        device: n(stat.st_dev),
        counted: Counted {
            worktrees: vec![0; trees.len()],
            ..Counted::default()
        },
        trees,
        seen: HashSet::from([identity(&stat)]),
        entries: 0,
        stop: stop.clone(),
        open: open.clone(),
    };
    let mut found = Vec::new();
    match is_dir(&stat) {
        true => walk.enter(fd, &stat, root.to_owned(), Bucket::Main, 0, &mut found)?,
        false => walk.counted.add(&stat, Bucket::Main),
    }
    while let Some(dir) = found.pop() {
        walk.stopped()?;
        let opened = rustix::fs::openat(&dir.parent.fd, &dir.name, DIRECTORY, Mode::empty());
        let opened = opened.and_then(|fd| Ok((rustix::fs::fstat(&fd)?, fd)));
        match opened {
            Err(error) if exhausted(error) => return Err(error.into()),
            // The same directory that was found, not another put in its place.
            Ok((now, fd)) if identity(&now) == identity(&dir.stat) => {
                let (stat, path, within) = (&dir.stat, dir.path, dir.within);
                walk.enter(fd, stat, path, within, dir.depth, &mut found)?;
            }
            _ => {
                walk.counted.add(&dir.stat, dir.within);
                walk.counted.unreadable += 1;
            }
        }
    }
    let worktrees = walk.trees.into_iter().zip(walk.counted.worktrees);
    Ok(Tally {
        total: Bytes(walk.counted.total),
        builds: Bytes(walk.counted.builds),
        worktrees: worktrees.map(|(dir, bytes)| (dir, Bytes(bytes))).collect(),
        unreadable: walk.counted.unreadable,
    })
}

impl Walk {
    fn stopped(&self) -> io::Result<()> {
        if !self.stop.is_stopped() {
            return Ok(());
        }
        let entries = self.entries;
        Err(io::Error::other(format!(
            "given up after {entries} entries"
        )))
    }

    /// Count an opened directory and its files, and keep its directories for later.
    fn enter(
        &mut self,
        fd: OwnedFd,
        stat: &Stat,
        path: PathBuf,
        within: Bucket,
        depth: usize,
        found: &mut Vec<Found>,
    ) -> io::Result<()> {
        let bucket = self.bucket_of(&fd, &path, within);
        self.counted.add(stat, bucket);
        let entries = match Dir::read_from(&fd) {
            Err(error) if exhausted(error) => return Err(error.into()),
            Err(_) => {
                self.counted.unreadable += 1;
                return Ok(());
            }
            Ok(entries) => entries,
        };
        let fd = Rc::new(Held::new(fd, &self.open));
        for entry in entries {
            let Ok(entry) = entry else {
                self.counted.unreadable += 1;
                break;
            };
            let name = entry.file_name();
            if [c".", c".."].contains(&name) {
                continue;
            }
            self.entries += 1;
            if self.entries.is_multiple_of(STOP_EVERY) {
                self.stopped()?;
            }
            let Ok(stat) = rustix::fs::statat(&fd.fd, name, AtFlags::SYMLINK_NOFOLLOW) else {
                self.counted.unreadable += 1;
                continue;
            };
            if n(stat.st_dev) != self.device {
                continue;
            }
            let dir = is_dir(&stat);
            // A directory too, which a bind mount can show twice, or inside itself.
            if dir || n(stat.st_nlink) > 1 {
                if self.seen.contains(&identity(&stat)) {
                    continue;
                }
                if self.seen.len() >= MOST_SEEN {
                    if dir {
                        let why = format!("more than {MOST_SEEN} directories and hard links");
                        return Err(io::Error::other(why));
                    }
                    self.counted.unreadable += 1;
                    continue;
                }
                self.seen.insert(identity(&stat));
            }
            if dir && depth >= MOST_DEPTH {
                let why = format!("deeper than {MOST_DEPTH} directories");
                return Err(io::Error::other(why));
            }
            match dir {
                true => found.push(Found {
                    parent: fd.clone(),
                    name: name.to_owned(),
                    stat,
                    path: path.join(OsStr::from_bytes(name.to_bytes())),
                    within: bucket,
                    depth: depth + 1,
                }),
                false => self.counted.add(&stat, bucket),
            }
        }
        Ok(())
    }

    /// A directory in a worktree belongs to it, and one in a build to that; any other is a
    /// worktree, a build or neither by itself.
    fn bucket_of(&self, fd: &OwnedFd, dir: &Path, within: Bucket) -> Bucket {
        if within != Bucket::Main {
            return within;
        }
        if let Some(n) = self.trees.iter().position(|tree| tree == dir) {
            return Bucket::Worktree(n);
        }
        match regular(fd, CACHEDIR_TAG) {
            true => Bucket::Build,
            false => Bucket::Main,
        }
    }
}

/// Whether `name` in the directory is a regular file, not followed.
fn regular(dir: &OwnedFd, name: impl rustix::path::Arg) -> bool {
    let stat = rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW);
    stat.is_ok_and(|stat| FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile)
}

#[derive(Default)]
struct Counted {
    total: u64,
    builds: u64,
    worktrees: Vec<u64>,
    unreadable: usize,
}

impl Counted {
    fn add(&mut self, stat: &Stat, bucket: Bucket) {
        let bytes = n(stat.st_blocks).saturating_mul(BLOCK);
        self.total += bytes;
        match bucket {
            Bucket::Main => {}
            Bucket::Build => self.builds += bytes,
            Bucket::Worktree(n) => self.worktrees[n] += bytes,
        }
    }
}

/// The worktrees in `root` that its git lists, each by the path the walk reaches it at:
/// `.git/worktrees/*/gitdir` names each one's `.git`. Read as small regular files, none
/// through a symlink; no git is run.
fn worktrees(root: &Path) -> Vec<PathBuf> {
    let open = |at: &OwnedFd, name: &CStr| rustix::fs::openat(at, name, DIRECTORY, Mode::empty());
    let git = rustix::fs::openat(CWD, root.join(".git"), DIRECTORY, Mode::empty());
    let Ok(listed) = git.and_then(|git| open(&git, c"worktrees")) else {
        return Vec::new();
    };
    let Ok(entries) = Dir::read_from(&listed) else {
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
    let mut trees: Vec<_> = entries
        .map_while(Result::ok)
        .filter(|entry| ![c".", c".."].contains(&entry.file_name()))
        .take(MOST_WORKTREES)
        .filter_map(|entry| open(&listed, entry.file_name()).ok())
        .filter_map(|one| small(&one, c"gitdir"))
        .filter_map(|gitdir| Some(Path::new(gitdir.trim()).parent()?.to_owned()))
        .filter_map(under)
        .collect();
    trees.sort();
    trees.dedup();
    trees
}

/// A small regular file's text: never through a symlink, never a FIFO or a device, which
/// could keep the walk waiting or reading for good.
fn small(dir: &OwnedFd, name: &CStr) -> Option<String> {
    if !regular(dir, name) {
        return None;
    }
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(dir, name, flags, Mode::empty()).ok()?;
    let stat = rustix::fs::fstat(&fd).ok()?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return None;
    }
    let mut text = String::new();
    let file = fs::File::from(fd);
    file.take(MOST_GITDIR).read_to_string(&mut text).ok()?;
    Some(text)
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

    fn size(&self, dir: &Path, _: &Stop) -> Result<Tally, String> {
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
        let before = OsDisks.size(root.path(), &Stop::default()).unwrap().total;
        fs::hard_link(&a, root.path().join("b")).unwrap();
        let after = OsDisks.size(root.path(), &Stop::default()).unwrap();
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
        let tally = OsDisks.size(root.path(), &Stop::default()).unwrap();
        assert_eq!(tally.total.0, blocks(root.path()) + blocks(&link));
    }

    #[test]
    fn a_tagged_directory_is_a_build() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        file(&target.join(CACHEDIR_TAG), 43);
        file(&target.join("debug/deps/big"), 128 * 1024);
        file(&root.path().join("src/lib.rs"), 4096);
        let tally = OsDisks.size(root.path(), &Stop::default()).unwrap();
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
        let tally = OsDisks.size(root.path(), &Stop::default()).unwrap();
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
        let tally = OsDisks.size(root.path(), &Stop::default());
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        // Root reads it anyway.
        let root_reads = rustix::process::geteuid().is_root();
        assert_eq!(tally.unwrap().unreadable, usize::from(!root_reads));
    }

    #[test]
    fn a_directory_that_is_not_there_takes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let gone = root.path().join("gone");
        assert_eq!(OsDisks.size(&gone, &Stop::default()), Ok(Tally::default()));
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

    #[test]
    fn a_walk_that_is_stopped_ends_with_an_error() {
        let root = tempfile::tempdir().unwrap();
        file(&root.path().join("a/b/c"), 10);
        let stop = Stop::default();
        stop.stop();
        let given_up = OsDisks.size(root.path(), &stop).unwrap_err();
        assert!(given_up.contains("given up after 1 entries"), "{given_up}");
    }

    /// A repo whose git lists one worktree, through `gitdir`, which `put` makes for the
    /// repo's directory.
    fn listing(put: impl Fn(&Path, &Path)) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let listed = root.path().join(".git/worktrees/agent-1");
        fs::create_dir_all(&listed).unwrap();
        put(&listed.join("gitdir"), root.path());
        root
    }

    /// `<root>/tree/.git`, which names the worktree `<root>/tree`.
    fn in_tree(root: &Path) -> String {
        format!("{}/tree/.git\n", root.display())
    }

    #[test]
    fn a_small_regular_gitdir_is_read() {
        let regular = listing(|gitdir, root| fs::write(gitdir, in_tree(root)).unwrap());
        assert_eq!(worktrees(regular.path()), [regular.path().join("tree")]);
    }

    #[test]
    fn a_gitdir_that_is_a_fifo_is_not_read() {
        let fifo = listing(|gitdir, _| {
            let fifo = rustix::fs::FileType::Fifo;
            rustix::fs::mknodat(CWD, gitdir, fifo, Mode::RUSR | Mode::WUSR, 0).unwrap();
        });
        assert_eq!(worktrees(fifo.path()), Vec::<PathBuf>::new());
        assert!(OsDisks.size(fifo.path(), &Stop::default()).is_ok());
    }

    #[test]
    fn a_gitdir_that_is_a_symlink_is_not_followed() {
        let elsewhere = tempfile::tempdir().unwrap();
        let target = elsewhere.path().join("gitdir");
        let linked = listing(|gitdir, root| {
            fs::write(&target, in_tree(root)).unwrap();
            symlink(&target, gitdir).unwrap();
        });
        assert_eq!(worktrees(linked.path()), Vec::<PathBuf>::new());
    }

    #[test]
    fn only_the_start_of_a_big_gitdir_is_read() {
        // Whole, it names a worktree in the repo; its first 4 KB name the repo itself.
        let long = "a".repeat(2 * MOST_GITDIR as usize);
        let big = listing(|gitdir, root| {
            fs::write(gitdir, format!("{}/{long}/.git", root.display())).unwrap();
        });
        assert_eq!(worktrees(big.path()), Vec::<PathBuf>::new());
    }

    #[test]
    fn a_git_that_is_a_symlink_lists_no_worktrees() {
        let root = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let listed = elsewhere.path().join(".git/worktrees/agent-1");
        fs::create_dir_all(&listed).unwrap();
        fs::write(listed.join("gitdir"), in_tree(root.path())).unwrap();
        symlink(elsewhere.path().join(".git"), root.path().join(".git")).unwrap();
        assert_eq!(worktrees(root.path()), Vec::<PathBuf>::new());
    }

    /// `depth` directories, one in the other, each with a sibling that waits.
    fn chain(depth: usize) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let mut at = root.path().to_owned();
        for _ in 0..depth {
            fs::create_dir(at.join("sibling")).unwrap();
            at.push("d");
            fs::create_dir(&at).unwrap();
        }
        root
    }

    #[test]
    fn a_walk_keeps_a_directory_open_per_level_at_most() {
        let root = chain(MOST_DEPTH);
        let (tally, most_open) = walk_counting(root.path(), &Stop::default());
        assert_eq!(tally.unwrap().unreadable, 0);
        assert!(most_open <= MOST_DEPTH + 1, "{most_open} open");
    }

    #[test]
    fn a_walk_deeper_than_the_most_ends_with_an_error() {
        let root = chain(MOST_DEPTH + 10);
        let (tally, most_open) = walk_counting(root.path(), &Stop::default());
        let error = tally.unwrap_err().to_string();
        assert_eq!(error, format!("deeper than {MOST_DEPTH} directories"));
        assert!(most_open <= MOST_DEPTH + 1, "{most_open} open");
    }

    #[test]
    fn a_walk_is_stopped_inside_a_big_directory_too() {
        let root = tempfile::tempdir().unwrap();
        for n in 0..STOP_EVERY + 1 {
            fs::write(root.path().join(n.to_string()), "").unwrap();
        }
        let stop = Stop::default();
        stop.stop();
        let open = Rc::new(Open::default());
        let mut walk = Walk {
            device: 0,
            trees: Vec::new(),
            counted: Counted::default(),
            seen: HashSet::new(),
            entries: 0,
            stop,
            open: open.clone(),
        };
        let fd = rustix::fs::open(root.path(), DIRECTORY, Mode::empty()).unwrap();
        let stat = rustix::fs::fstat(&fd).unwrap();
        let path = root.path().to_owned();
        let entered = walk.enter(fd, &stat, path, Bucket::Main, 0, &mut Vec::new());
        let error = entered.unwrap_err().to_string();
        assert_eq!(error, format!("given up after {STOP_EVERY} entries"));
    }
}
