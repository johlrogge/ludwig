//! The version of Ludwig's guide that a session last saw, kept by its commands, so that
//! `ludwig inbox` can tell it when the daemon serves another: across polls, restarts and
//! inbox runs alike.

use std::fs;
use std::io;
use std::path::PathBuf;

use attachment::ContentHash;
use bus::SessionId;

pub trait GuideSeen {
    /// `None` if the session never saw one.
    fn get(&self, session: &SessionId) -> io::Result<Option<String>>;
    fn set(&self, session: &SessionId, version: &str) -> io::Result<()>;
}

/// One small file per session in a directory of the session's own home.
pub struct SeenFiles(pub PathBuf);

impl SeenFiles {
    /// A session id may be anything but empty, so the file is named by its hash.
    fn file(&self, session: &SessionId) -> PathBuf {
        let id = String::from(session.clone());
        self.0.join(ContentHash::of(id.as_bytes()).to_string())
    }
}

impl GuideSeen for SeenFiles {
    fn get(&self, session: &SessionId) -> io::Result<Option<String>> {
        match fs::read_to_string(self.file(session)) {
            Ok(version) => Ok(Some(version.trim().to_owned())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn set(&self, session: &SessionId, version: &str) -> io::Result<()> {
        fs::create_dir_all(&self.0)?;
        // Written whole, then put in place: a reader never sees half of it.
        let file = self.file(session);
        let new = file.with_extension("new");
        fs::write(&new, version)?;
        fs::rename(new, file)
    }
}

#[cfg(test)]
#[derive(Default)]
pub struct MemorySeen(std::sync::Mutex<std::collections::BTreeMap<SessionId, String>>);

#[cfg(test)]
impl GuideSeen for MemorySeen {
    fn get(&self, session: &SessionId) -> io::Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(session).cloned())
    }

    fn set(&self, session: &SessionId, version: &str) -> io::Result<()> {
        let mut seen = self.0.lock().unwrap();
        seen.insert(session.clone(), version.to_owned());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_finds_the_version_it_saw_last_and_no_other_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let memory = MemorySeen::default();
        let files = SeenFiles(dir.path().join("guide"));
        let [a, b, slashed] = ["a", "b", "../../a"].map(|id| id.parse().unwrap());
        for seen in [&memory as &dyn GuideSeen, &files] {
            assert_eq!(seen.get(&a).unwrap(), None);
            seen.set(&a, "1").unwrap();
            seen.set(&a, "2").unwrap();
            seen.set(&slashed, "3").unwrap();
            assert_eq!(seen.get(&a).unwrap().as_deref(), Some("2"));
            assert_eq!(seen.get(&b).unwrap(), None);
            assert_eq!(seen.get(&slashed).unwrap().as_deref(), Some("3"));
        }
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            1,
            "all in its dir"
        );
    }
}
