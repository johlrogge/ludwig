//! The place of an errand's state: where it is kept, for the operator alone.

use std::fs::{self, DirBuilder, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn the_state_is_the_operators_alone() {
        let root = tempfile::tempdir().unwrap();
        let kept = root.path().join("state/presemble/infra-plan");
        state(&kept).unwrap();
        for dir in [&kept, &kept.parent().unwrap().to_owned()] {
            assert_eq!(fs::metadata(dir).unwrap().mode() & 0o777, 0o700, "{dir:?}");
        }
        fs::set_permissions(&kept, Permissions::from_mode(0o755)).unwrap();
        state(&kept).unwrap();
        assert_eq!(fs::metadata(&kept).unwrap().mode() & 0o777, 0o700);
    }
}
