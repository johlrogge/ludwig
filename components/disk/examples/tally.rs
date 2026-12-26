//! What a directory takes of its disk, and how long the walk took: `just disk <dir>`.

use std::path::PathBuf;
use std::time::Instant;

use disk::{Disks, OsDisks, Stop};

fn main() -> Result<(), String> {
    let dir: PathBuf = std::env::args_os()
        .nth(1)
        .ok_or("usage: tally <dir>")?
        .into();
    let began = Instant::now();
    let tally = OsDisks.size(&dir, &Stop::default())?;
    let took = began.elapsed();
    let space = OsDisks.space(&dir)?;
    println!("{}: {}", dir.display(), tally.total);
    println!("  builds: {}", tally.builds);
    for (tree, bytes) in &tally.worktrees {
        println!("  worktree {}: {bytes}", tree.display());
    }
    println!("  worktrees together: {}", tally.in_worktrees());
    println!("  unreadable: {}", tally.unreadable);
    let (mount, free, size) = (space.mount.display(), space.free, space.size);
    println!("its disk, {mount}, has {free} free of {size}");
    println!("the walk took {took:.1?}");
    Ok(())
}
