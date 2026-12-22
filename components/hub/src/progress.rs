//! What each session says it does now, with `ludwig doing`. Never a fact: it only tells
//! what goes on, and is gone when the daemon restarts. A status or a block from the session
//! ends it, and so does the end of the session.

use std::collections::BTreeMap;

use bus::text::{is_format, is_unprintable};
use bus::{RepoName, SessionId, Speaker};
use chrono::{DateTime, TimeDelta, Utc};

/// The most characters it may have.
pub const LONGEST_DOING: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DoingError {
    #[error("the text is empty")]
    Empty,
    #[error("the text is {0} characters, longer than {LONGEST_DOING}")]
    TooLong(usize),
    #[error(
        "a session that came through its repo's own door said what it does; only that \
         door may change it"
    )]
    Proven,
    #[error("Ludwig hasn't heard from this session yet")]
    NotHeardFrom,
    #[error("the text must be one line, without control or format characters: {0:?}")]
    Unprintable(String),
}

/// What a session does, as it may be shown: trimmed, one line of at most
/// [`LONGEST_DOING`] characters, nothing in it that moves the cursor or hides.
pub fn check_doing(text: &str) -> Result<String, DoingError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(DoingError::Empty);
    }
    if text.chars().any(|c| is_unprintable(c) || is_format(c)) {
        return Err(DoingError::Unprintable(text.to_owned()));
    }
    let length = text.chars().count();
    if length > LONGEST_DOING {
        return Err(DoingError::TooLong(length));
    }
    Ok(text.to_owned())
}

/// What a session said it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub text: String,
    pub at: DateTime<Utc>,
    /// Whether it came through its repo's own door.
    pub proven: bool,
}

/// A session of a repo: the same id may be claimed for another repo.
pub type Key = (RepoName, SessionId);

/// For how long a session that polls `ludwig inbox` counts as still waiting there. Waiting
/// sessions poll every second.
const POLLING: TimeDelta = TimeDelta::seconds(5);

#[derive(Default)]
pub struct Progress {
    said: BTreeMap<Key, Said>,
    /// When each session last asked for its next message.
    polled: BTreeMap<Key, DateTime<Utc>>,
}

fn key(speaker: &Speaker) -> Key {
    (speaker.repo().clone(), speaker.session().clone())
}

impl Progress {
    /// It replaces what the session said before, unless only its own word says that it is
    /// of the repo and the session proved that before.
    pub fn set(
        &mut self,
        speaker: &Speaker,
        text: String,
        at: DateTime<Utc>,
    ) -> Result<(), DoingError> {
        let key = key(speaker);
        if !self.may_change(&key, speaker) {
            return Err(DoingError::Proven);
        }
        let proven = speaker.is_proven();
        self.said.insert(key, Said { text, at, proven });
        Ok(())
    }

    /// The session says a status or is blocked: it no longer does what it said. A claim
    /// never ends what was proven.
    pub fn clear(&mut self, speaker: &Speaker) {
        let key = key(speaker);
        if self.may_change(&key, speaker) {
            self.said.remove(&key);
        }
    }

    /// The session asks for its next message. If it didn't just before, it begins to wait in
    /// `ludwig inbox`: it is idle, and no longer does what it said before. What it says
    /// while an inbox waits in the background stays.
    pub fn polls(&mut self, speaker: &Speaker, now: DateTime<Utc>) {
        let key = key(speaker);
        let polling = |at: &DateTime<Utc>| *at <= now && now - *at <= POLLING;
        self.polled.retain(|_, at| polling(at));
        let began = !self.polled.contains_key(&key);
        self.polled.insert(key, now);
        if began {
            self.clear(speaker);
        }
    }

    fn may_change(&self, key: &Key, speaker: &Speaker) -> bool {
        let proven = self.said.get(key).is_some_and(|said| said.proven);
        speaker.is_proven() || !proven
    }

    /// Forget every session that doesn't go on.
    pub fn keep(&mut self, goes_on: impl Fn(&Key, &Said) -> bool) {
        self.said.retain(|key, said| goes_on(key, said));
    }

    /// The latest of a repo's sessions that `goes_on`.
    pub fn of(&self, repo: &RepoName, goes_on: impl Fn(&Key, &Said) -> bool) -> Option<&Said> {
        let said = self.said.iter();
        let said = said.filter(|(key, said)| key.0 == *repo && goes_on(key, said));
        said.map(|(_, said)| said).max_by_key(|said| said.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_of_text_is_what_a_session_does() {
        assert_eq!(
            check_doing("  Writing the guide \n").unwrap(),
            "Writing the guide"
        );
        assert_eq!(check_doing(" \t"), Err(DoingError::Empty));
        assert_eq!(check_doing(&"a".repeat(LONGEST_DOING)).unwrap().len(), 200);
        assert_eq!(check_doing(&"ä".repeat(201)), Err(DoingError::TooLong(201)));
        for trick in [
            "a\nb",
            "a\rb",
            "a\u{1b}[2Jb",
            "a\u{2028}b",
            "a\u{202e}b",
            "a\u{200b}b",
        ] {
            let refused = check_doing(trick);
            assert!(
                matches!(refused, Err(DoingError::Unprintable(_))),
                "{trick:?}"
            );
        }
    }
}
