//! What each session says it does now, with `ludwig doing`. Never a fact: it only tells
//! what goes on, and is gone when the daemon restarts. A status or a block from the session
//! ends it, and so does the end of the session.

use std::collections::BTreeMap;

use bus::text::{is_format, is_unprintable};
use bus::{RepoName, SessionId, Speaker};
use chrono::{DateTime, Utc};

/// The most characters it may have.
pub const LONGEST_DOING: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DoingError {
    #[error("the text is empty")]
    Empty,
    #[error("the text is {0} characters, longer than {LONGEST_DOING}")]
    TooLong(usize),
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
    pub repo: RepoName,
    pub text: String,
    pub at: DateTime<Utc>,
    /// Whether it came through its repo's own door.
    pub proven: bool,
}

#[derive(Default)]
pub struct Progress(BTreeMap<SessionId, Said>);

impl Progress {
    /// It replaces what the session said before.
    pub fn set(&mut self, speaker: &Speaker, text: String, at: DateTime<Utc>) {
        let said = Said {
            repo: speaker.repo().clone(),
            text,
            at,
            proven: speaker.is_proven(),
        };
        self.0.insert(speaker.session().clone(), said);
    }

    pub fn clear(&mut self, speaker: &Speaker) {
        self.0.remove(speaker.session());
    }

    /// The latest of a repo's sessions that `goes_on`.
    pub fn of(
        &self,
        repo: &RepoName,
        goes_on: impl Fn(&SessionId, &Said) -> bool,
    ) -> Option<&Said> {
        let said = self
            .0
            .iter()
            .filter(|(id, said)| said.repo == *repo && goes_on(id, said));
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
