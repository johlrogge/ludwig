//! The version of Ludwig's guide that a session last saw, kept by its commands, so that
//! `ludwig inbox` can tell it when the daemon serves another: across polls, restarts and
//! inbox runs alike.

use std::cell::Cell;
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

impl<T: GuideSeen + ?Sized> GuideSeen for &T {
    fn get(&self, session: &SessionId) -> io::Result<Option<String>> {
        (**self).get(session)
    }

    fn set(&self, session: &SessionId, version: &str) -> io::Result<()> {
        (**self).set(session, version)
    }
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

/// What a session's commands keep, or what keeps them from it. Keeping it is a help, not
/// a must: once it fails, that is said once, and the commands go on without it.
pub struct Kept<'a> {
    seen: Result<Box<dyn GuideSeen + 'a>, String>,
    place: String,
    tell: Box<dyn Fn(&str) + 'a>,
    told: Cell<bool>,
}

impl<'a> Kept<'a> {
    /// `seen` is where it is kept, or why there is no such place.
    pub fn new(
        seen: Result<Box<dyn GuideSeen + 'a>, String>,
        place: String,
        tell: impl Fn(&str) + 'a,
    ) -> Self {
        Self {
            seen,
            place,
            tell: Box::new(tell),
            told: Cell::new(false),
        }
    }

    /// The version the session saw; `None` once it can't be told.
    pub fn get(&self, session: &SessionId) -> Option<String> {
        let seen = self.seen.as_ref().map_err(Clone::clone);
        let got = seen.and_then(|seen| seen.get(session).map_err(|e| e.to_string()));
        got.unwrap_or_else(|error| self.failed(&error))
    }

    pub fn set(&self, session: &SessionId, version: &str) {
        let seen = self.seen.as_ref().map_err(Clone::clone);
        let set = seen.and_then(|seen| seen.set(session, version).map_err(|e| e.to_string()));
        if let Err(error) = set {
            self.failed(&error);
        }
    }

    fn failed(&self, error: &str) -> Option<String> {
        if !self.told.replace(true) {
            let place = &self.place;
            (self.tell)(&format!(
                "can't keep the guide version in {place}: {error}; you won't be told when it \
                 changes"
            ));
        }
        None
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

    /// Fails to read and to write.
    struct Broken;

    impl GuideSeen for Broken {
        fn get(&self, _: &SessionId) -> io::Result<Option<String>> {
            Err(io::ErrorKind::PermissionDenied.into())
        }

        fn set(&self, _: &SessionId, _: &str) -> io::Result<()> {
            Err(io::ErrorKind::ReadOnlyFilesystem.into())
        }
    }

    #[test]
    fn what_can_t_be_kept_is_told_once_and_then_does_without() {
        let told = std::cell::RefCell::new(Vec::new());
        let tell = |line: &str| told.borrow_mut().push(line.to_owned());
        let a = "a".parse().unwrap();
        for seen in [
            Ok(Box::new(Broken) as Box<dyn GuideSeen>),
            Err("no HOME".into()),
        ] {
            let kept = Kept::new(seen, "/state/ludwig/guide".into(), tell);
            assert_eq!(kept.get(&a), None);
            kept.set(&a, "1");
            assert_eq!(kept.get(&a), None);
        }
        let told = told.into_inner();
        assert_eq!(told.len(), 2, "{told:?}");
        assert!(told[0].starts_with("can't keep the guide version in /state/ludwig/guide: "));
        assert!(told[0].ends_with("; you won't be told when it changes"));
        assert!(told[1].contains("no HOME"));
    }
}
