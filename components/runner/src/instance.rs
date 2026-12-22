use std::fs::{self, DirBuilder, Permissions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

use bus::RepoName;
use sandbox::Places;
use sha2::{Digest, Sha256};

use crate::UnitsError;
use crate::trace::with_ending;

/// The longest path that a socket can have.
const MAX_SOCKET_PATH: usize = 107;

/// One Ludwig, told apart from others by where its files are. The names of its units and
/// its directory for terminals contain a key made from those places, so a daemon on
/// temporary directories and the real one can't reach each other's sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    key: String,
    terminals: PathBuf,
    homes: PathBuf,
}

impl Instance {
    /// `data` is where this Ludwig keeps its log, and `runtime` where its sockets are.
    pub fn new(data: &Path, runtime: &Path) -> Self {
        let mut hash = Sha256::new();
        for dir in [data, runtime] {
            // The same place however it is written, such as with a slash at the end.
            let dir: PathBuf = dir.components().collect();
            // A path can't contain a zero, so no two pairs look the same.
            hash.update(dir.as_os_str().as_bytes());
            hash.update([0]);
        }
        let key: String = hash.finalize()[..4]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let terminals = runtime.join(format!("ludwig-{key}"));
        let homes = data.join("homes");
        Self {
            key,
            terminals,
            homes,
        }
    }

    pub(crate) fn unit(&self, repo: &RepoName) -> String {
        format!("ludwig-{}-{}.service", self.key, escape(repo))
    }

    /// The repo that a unit is for, if it is one of this Ludwig's.
    pub(crate) fn repo(&self, unit: &str) -> Option<RepoName> {
        let name = unit.strip_prefix(&format!("ludwig-{}-", self.key))?;
        unescape(name.strip_suffix(".service")?)
    }

    /// Matches every unit of this Ludwig that systemd still knows.
    pub(crate) fn units(&self) -> String {
        format!("ludwig-{}-*.service", self.key)
    }

    /// systemd puts this slice inside `ludwig.slice`, because of its name.
    pub(crate) fn slice(&self) -> String {
        format!("ludwig-{}.slice", self.key)
    }

    /// The directory for the sockets of the sessions' terminals.
    pub(crate) fn terminals(&self) -> &Path {
        &self.terminals
    }

    /// The socket of the terminal that a repo's session is in.
    pub fn terminal(&self, repo: &RepoName) -> PathBuf {
        with_ending(&self.trace(repo), ".sock")
    }

    /// The directory of the socket that only this repo's sandbox gets. The sandbox has the
    /// directory mounted and not the socket, which is another one after a restart of Ludwig.
    pub fn door(&self, repo: &RepoName) -> PathBuf {
        self.terminals.join("doors").join(dir_name(repo))
    }

    /// Make sure that the directory of a repo's own socket is there, for the operator alone,
    /// and tell where the socket goes.
    pub fn make_door(&self, repo: &RepoName) -> Result<PathBuf, UnitsError> {
        let door = self.door(repo);
        let socket = door.join("ludwig.sock");
        check_socket_path(&socket)?;
        make_private(&door)
            .map_err(|e| UnitsError(format!("cannot prepare {}: {e}", door.display())))?;
        Ok(socket)
    }

    /// Where the files of a repo's latest run are, up to their endings.
    pub(crate) fn trace(&self, repo: &RepoName) -> PathBuf {
        self.terminals.join(escape(repo))
    }

    /// Everything that belongs to one repo's sandbox alone.
    pub fn places(&self, repo: &RepoName) -> Places {
        Places {
            home: self.homes.join(dir_name(repo)),
            door: self.door(repo),
            guard: self.terminals.join("guards").join(dir_name(repo)),
            agent: self.terminals.join("agents").join(dir_name(repo)),
        }
    }

    /// Where `bws` gets its settings, which keep it from writing anything else.
    pub fn bws(&self) -> PathBuf {
        self.terminals.join("bws")
    }

    /// A link to the `dtach` that holds the terminals, for joining one from a shell that
    /// has no `dtach`.
    pub fn dtach(&self) -> PathBuf {
        self.terminals.join("dtach")
    }
}

pub(crate) fn check_socket_path(path: &Path) -> Result<(), UnitsError> {
    if path.as_os_str().len() > MAX_SOCKET_PATH {
        let path = path.display();
        return Err(UnitsError(format!("{path} is too long for a socket")));
    }
    Ok(())
}

fn make_private(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    // It may have been there already.
    fs::set_permissions(dir, Permissions::from_mode(0o700))
}

/// The repo's name as a part of a unit's name, where systemd allows few characters. The
/// others become `\x` and two digits for each byte, as systemd does it itself.
fn escape(repo: &RepoName) -> String {
    let name = repo.to_string();
    let escaped = name.bytes().map(|byte| match byte {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
            char::from(byte).to_string()
        }
        other => format!("\\x{other:02x}"),
    });
    escaped.collect()
}

/// The repo's name as that of a directory.
fn dir_name(repo: &RepoName) -> String {
    match escape(repo) {
        // These two would lead elsewhere.
        dots if dots == "." || dots == ".." => dots.replace('.', "\\x2e"),
        name => name,
    }
}

fn unescape(name: &str) -> Option<RepoName> {
    let mut parts = name.split("\\x");
    let mut bytes = parts.next()?.as_bytes().to_vec();
    for part in parts {
        let (byte, rest) = part.split_at_checked(2)?;
        bytes.push(u8::from_str_radix(byte, 16).ok()?);
        bytes.extend(rest.as_bytes());
    }
    String::from_utf8(bytes).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(data: &str, runtime: &str) -> Instance {
        Instance::new(Path::new(data), Path::new(runtime))
    }

    fn name(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    #[test]
    fn two_ludwigs_share_no_unit_slice_or_directory() {
        let places = [
            ("/home/n/.local/share/ludwig", "/run/user/1000"),
            ("/tmp/data/ludwig", "/tmp/run"),
            ("/tmp/data/ludwig", "/run/user/1000"),
            ("/home/n/.local/share/ludwig", "/tmp/run"),
        ];
        let repo = name("utsikt");
        for (i, one) in places.iter().enumerate() {
            let a = instance(one.0, one.1);
            assert_eq!(a, instance(one.0, one.1), "the same after a restart");
            for other in &places[i + 1..] {
                let b = instance(other.0, other.1);
                assert_ne!(a.unit(&repo), b.unit(&repo));
                assert_ne!(a.slice(), b.slice());
                assert_ne!(a.terminals(), b.terminals());
                assert_eq!(b.repo(&a.unit(&repo)), None);
                assert_ne!(a.units(), b.units());
            }
        }
    }

    #[test]
    fn every_name_gives_a_valid_unit_of_its_own() {
        let instance = instance("/data", "/run");
        let names = [
            "utsikt", "my repo", "my-repo", "a@b", "a\\x20b", "a b", "å%n",
        ];
        let mut units = names.map(|n| instance.unit(&name(n)));
        assert_eq!(
            units.each_ref().map(|u| instance.repo(u)),
            names.map(|n| Some(name(n)))
        );
        assert!(units[1].ends_with(r"-my\x20repo.service"));
        for unit in &units {
            let valid = |c: char| c.is_ascii_alphanumeric() || "-_.\\".contains(c);
            assert!(unit.chars().all(valid), "{unit}");
        }
        units.sort();
        assert!(units.windows(2).all(|pair| pair[0] != pair[1]));
    }

    #[test]
    fn a_door_that_was_there_is_made_private() {
        let root = tempfile::tempdir().unwrap();
        let instance = Instance::new(Path::new("/data"), root.path());
        let door = instance.door(&name("utsikt"));
        fs::create_dir_all(&door).unwrap();
        fs::set_permissions(&door, Permissions::from_mode(0o755)).unwrap();
        let socket = instance.make_door(&name("utsikt")).unwrap();
        assert_eq!(socket, door.join("ludwig.sock"));
        let mode = fs::metadata(&door).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn no_name_leads_out_of_the_directory() {
        let instance = instance("/data", "/run");
        for path in [
            instance.terminal(&name("..")),
            with_ending(&instance.trace(&name("..")), ".ended"),
        ] {
            assert_eq!(path.parent(), Some(instance.terminals()));
        }
        for (of, dir) in [
            ("..", r"\x2e\x2e"),
            (".", r"\x2e"),
            (".x", ".x"),
            ("a b", r"a\x20b"),
        ] {
            let doors = instance.terminals().join("doors");
            assert_eq!(instance.door(&name(of)), doors.join(dir));
            let Places {
                home,
                door,
                guard,
                agent,
            } = instance.places(&name(of));
            assert_eq!(home, Path::new("/data/homes").join(dir));
            assert_eq!(door, doors.join(dir));
            assert_eq!(guard, instance.terminals().join("guards").join(dir));
            assert_eq!(agent, instance.terminals().join("agents").join(dir));
        }
    }
}
