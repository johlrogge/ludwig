//! The places of an errand's state: where it is kept, for the operator alone, and where
//! its box sees it, in the files that Ludwig wrote for the run.

use std::fs::{self, DirBuilder, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

use repos::RepoPath;

/// Make `kept`, and what leads there, for the operator alone; and make it so if it was
/// there.
pub fn state(kept: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(kept)?;
    let found = fs::symlink_metadata(kept)?;
    if !found.is_dir() {
        return Err(io::Error::other(format!(
            "{} is no directory",
            kept.display()
        )));
    }
    fs::set_permissions(kept, Permissions::from_mode(0o700))
}

/// Make the directory `at` in `dir`, where the state is mounted, through nothing but
/// directories: an empty one, or one that the files have, which the state then covers.
pub fn mount_point(dir: &Path, at: &RepoPath) -> io::Result<()> {
    let mut place = dir.to_owned();
    for part in at.as_str().split('/') {
        place.push(part);
        match fs::symlink_metadata(&place) {
            Ok(found) if found.is_dir() => {}
            Ok(_) => {
                let why = format!("{at} is a file in the checkout");
                return Err(io::Error::other(why));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(&place)?,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn the_state_is_the_operators_alone_and_its_place_is_made_in_the_files() {
        let root = tempfile::tempdir().unwrap();
        let kept = root.path().join("state/presemble/infra-plan");
        state(&kept).unwrap();
        for dir in [&kept, &kept.parent().unwrap().to_owned()] {
            assert_eq!(fs::metadata(dir).unwrap().mode() & 0o777, 0o700, "{dir:?}");
        }
        fs::set_permissions(&kept, Permissions::from_mode(0o755)).unwrap();
        state(&kept).unwrap();
        assert_eq!(fs::metadata(&kept).unwrap().mode() & 0o777, 0o700);

        let files = root.path().join("export");
        fs::create_dir_all(files.join("infra")).unwrap();
        fs::write(files.join("infra/file"), "x").unwrap();
        mount_point(&files, &"infra/openstack/.state".parse().unwrap()).unwrap();
        assert!(files.join("infra/openstack/.state").is_dir());
        let error = mount_point(&files, &"infra/file".parse().unwrap()).unwrap_err();
        assert_eq!(error.to_string(), "infra/file is a file in the checkout");
        std::os::unix::fs::symlink("/tmp", files.join("link")).unwrap();
        assert!(mount_point(&files, &"link/x".parse().unwrap()).is_err());
    }
}
