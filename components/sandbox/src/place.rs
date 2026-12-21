//! Directories that must be what they look like. A session can write in its repo and its
//! home, so what it left there may lead somewhere else when the next one is set up.

use std::fs::{self, DirBuilder, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Component, Path};

/// A directory that only the operator can enter, made if it isn't there.
pub fn private_dir(dir: &Path) -> io::Result<()> {
    if let Some(parent) = dir.parent() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
    }
    real_dir(dir)?;
    fs::set_permissions(dir, Permissions::from_mode(0o700))
}

/// Make the directory if there is nothing. A symbolic link to one is an error.
pub fn real_dir(dir: &Path) -> io::Result<()> {
    match unless_missing(fs::symlink_metadata(dir))? {
        Some(found) if found.is_dir() => Ok(()),
        Some(_) => {
            let error = format!("{} is not a plain directory", dir.display());
            Err(io::Error::other(error))
        }
        None => fs::create_dir(dir),
    }
}

/// The same for every part of `below`, a path inside `dir`.
pub fn real_dirs(dir: &Path, below: &Path) -> io::Result<()> {
    let mut dir = dir.to_owned();
    for part in below.components() {
        let Component::Normal(name) = part else {
            let error = format!("{} leads out of its place", below.display());
            return Err(io::Error::other(error));
        };
        dir.push(name);
        real_dir(&dir)?;
    }
    Ok(())
}

pub fn unless_missing<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_link_in_the_way_is_an_error_and_nothing_is_made_behind_it() {
        let root = tempfile::tempdir().unwrap();
        let [home, outside] = ["home", "outside"].map(|dir| root.path().join(dir));
        fs::create_dir(&outside).unwrap();
        private_dir(&home).unwrap();
        real_dirs(&home, Path::new("projects/utsikt")).unwrap();
        real_dirs(&home, Path::new("projects/utsikt")).unwrap();
        assert!(home.join("projects/utsikt").is_dir());

        symlink(&outside, home.join("srv")).unwrap();
        assert!(real_dirs(&home, Path::new("srv/mdma")).is_err());
        assert!(real_dirs(&home, Path::new("../outside/mdma")).is_err());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        assert!(private_dir(&home.join("srv")).is_err());
    }
}
