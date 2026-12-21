//! What no session may be given, whatever the list says.

use std::io;
use std::path::{Path, PathBuf};

/// Where keys are kept, below the home.
const KEYS: [&str; 3] = [".ssh", ".gnupg", ".password-store"];

/// Sockets are in these, and mounting one read-only doesn't stop its use. The Nix daemon's
/// is below `/nix`.
const SOCKETS: [&str; 6] = ["/run", "/proc", "/sys", "/dev", "/nix", "/tmp/.X11-unix"];

/// The operator's home, his keys, and what is Ludwig's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Private {
    /// Where it is really, like the places.
    home: Option<PathBuf>,
    places: Vec<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
pub enum PrivateError {
    #[error("cannot look at {}: {cause}", .path.display())]
    Unseen { path: PathBuf, cause: io::Error },
    #[error("{} is not a directory", .0.display())]
    NoDirectory(PathBuf),
    #[error("{} would give away your home", .0.display())]
    Home(PathBuf),
    #[error("{} is hidden in your home, where keys, logins and settings are", .0.display())]
    Hidden(PathBuf),
    #[error("{} would give away {}", .path.display(), .place.display())]
    Place { path: PathBuf, place: PathBuf },
}

impl Private {
    /// `own` is where Ludwig's data, settings and sockets are.
    pub fn new(home: Option<&Path>, own: impl IntoIterator<Item = PathBuf>) -> Self {
        let really = |path: PathBuf| path.canonicalize().unwrap_or(path);
        let keys = home.into_iter().flat_map(|home| KEYS.map(|k| home.join(k)));
        let places = own
            .into_iter()
            .chain(keys)
            .chain(SOCKETS.map(PathBuf::from));
        Self {
            home: home.map(|home| really(home.to_owned())),
            places: places.map(really).collect(),
        }
    }

    /// Where the directory is really, if a session may have it. Whoever can write next to
    /// it can make it a symbolic link later, so this is asked again at each start.
    pub fn resolve(&self, path: &Path) -> Result<PathBuf, PrivateError> {
        let unseen = |cause| PrivateError::Unseen {
            path: path.to_owned(),
            cause,
        };
        let path = path.canonicalize().map_err(unseen)?;
        if !path.is_dir() {
            return Err(PrivateError::NoDirectory(path));
        }
        self.check(&path)?;
        Ok(path)
    }

    /// `path` has no symbolic links in it.
    fn check(&self, path: &Path) -> Result<(), PrivateError> {
        if let Some(home) = &self.home {
            if home.starts_with(path) {
                return Err(PrivateError::Home(path.to_owned()));
            }
            let below = path.strip_prefix(home).ok();
            let first = below.and_then(|below| below.components().next());
            if first.is_some_and(|c| c.as_os_str().as_encoded_bytes().starts_with(b".")) {
                return Err(PrivateError::Hidden(path.to_owned()));
            }
        }
        let overlaps = |place: &&PathBuf| place.starts_with(path) || path.starts_with(place);
        match self.places.iter().find(overlaps) {
            Some(place) => Err(PrivateError::Place {
                path: path.to_owned(),
                place: place.clone(),
            }),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn what_is_private_is_refused_from_above_and_below() {
        let private = Private {
            home: Some("/home/nannette".into()),
            places: ["/data/ludwig", "/run", "/nix", "/vault/keys"]
                .map(PathBuf::from)
                .into(),
        };
        for (path, why) in [
            ("/", "/ would give away your home"),
            ("/home", "/home would give away your home"),
            ("/home/nannette", "would give away your home"),
            ("/home/nannette/.ssh", "is hidden in your home"),
            ("/home/nannette/.config/ludwig", "is hidden in your home"),
            ("/data", "/data would give away /data/ludwig"),
            ("/data/ludwig/homes/mdma", "would give away /data/ludwig"),
            ("/run/user/1000", "would give away /run"),
            ("/nix/var/nix", "would give away /nix"),
            ("/vault", "/vault would give away /vault/keys"),
        ] {
            let error = private.check(Path::new(path)).unwrap_err().to_string();
            assert!(error.contains(why), "{path}: {error}");
        }
        for path in [
            "/home/nannette/projects/mdma",
            "/home/nannette/projects/.dots",
            "/home/nannette2",
            "/data/ludwig2",
            "/srv/mdma",
        ] {
            private.check(Path::new(path)).unwrap();
        }
    }

    #[test]
    fn a_symbolic_link_hides_nothing() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let [home, keys, data, open] = ["home", "vault/keys", "data", "open"].map(|dir| {
            let dir = root.join(dir);
            std::fs::create_dir_all(&dir).unwrap();
            dir
        });
        symlink(&keys, home.join(".ssh")).unwrap();
        symlink(&data, root.join("data-link")).unwrap();
        let private = Private::new(Some(&home), [root.join("data-link")]);
        let link = |name: &str, to: &Path| {
            symlink(to, open.join(name)).unwrap();
            open.join(name)
        };
        for (name, to) in [("a", &home), ("b", &keys), ("c", &data), ("d", &root)] {
            assert!(private.resolve(&link(name, to)).is_err(), "{name}");
        }
        assert_eq!(private.resolve(&link("e", &open)).unwrap(), open);
        assert!(matches!(
            private.resolve(&open.join("none")),
            Err(PrivateError::Unseen { .. })
        ));
        std::fs::write(open.join("file"), "").unwrap();
        assert!(matches!(
            private.resolve(&open.join("file")),
            Err(PrivateError::NoDirectory(_))
        ));
    }
}
